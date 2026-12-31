# 0011. Errors and diagnostics

Status. Accepted. Recorded on 2026-12-11, accepted on 2026-12-25. It adds fields to the diagnostics schema of [0003](0003-stability.md) and uses the locators of [0002](0002-locators.md).

## Context

A caller needs to identify the problem, locate it in the input, and show the user how to fix it. Weavon reports each error, warning or hint as a JSON object called a diagnostic.

When this record was written, on 2026-12-11, these commands on `origin/main` wrote diagnostics as JSON.

| Output | Form on 2026-12-11 |
| --- | --- |
| `weavon lint --diagnostics json`, `weavon check --format json` | A JSON array of diagnostics on standard output |
| A conversion with `--diagnostics=json` | A JSON array of diagnostics. When the run fails, the array has one diagnostic for the error, on standard error, and Weavon exits with the exit code of the error. |
| The result of a `weavon mcp` tool that fails | `{"content": [...], "isError": true}`, with the error as text in `content` |

On that date, `render_json` in `crates/weavon-core/src/diagnostics.rs` wrote each diagnostic with these keys, in this order.

| Key | JSON type on 2026-12-11 | Content |
| --- | --- | --- |
| `code` | string | The stable code of the problem |
| `severity` | string | `"error"`, `"warning"`, `"info"` or `"hint"` |
| `message` | string | The text for a person |
| `location` | object or `null` | `file`, `start_line`, `start_col`, `end_line` and `end_col` of the source range |
| `secondary` | array | Related ranges, each with a `location` and a `label` |
| `help` | string or `null` | An explanation of a possible fix |
| `suggestion` | string or `null` | The replacement text, for example the nearest known name |

The table used three kinds of codes. A lint rule has the letter `W` and three digits, for example `W005` for a `#fragment` link with no matching target. An error of a run has the prefix `E_`, for example `E_IO` and `E_UNKNOWN_WRITER`. A message of a reader or a writer has the prefix `E_`, `W_` or `I_`, for example `W_DUPLICATE_LINK_REFERENCE`.

That output left three gaps.

- `location` has lines and columns. A PDF page, a slide and a spreadsheet cell have no line, so a diagnostic about them has no place.
- `suggestion` has no target. A program cannot tell if the text replaces a range of the input or an argument of the command. For example, `W005` suggests `#title` for a range of the input, and `E_UNKNOWN_WRITER` suggests `html` for the argument `-t htlm`.
- An MCP tool returned its error as text, so a client could not read its code.

`crates/weavon-core/src/diagnostics/envelope.rs` implements `DiagnosticEntry`, `DiagnosticFix`, `FixKind`, and `render_diagnostics_envelope` for version `"1.0"` of `"weavon.diagnostics"`.

The decision below defines the structured output contract. In `write_diagnostic`, an `E_` error with neither `loc` nor a structured fix also carries the fields of `ErrorRecord`. They are an integer `schema_version` of `1`, an `address` string or `null`, and a `fix` string or `null`. Rule 9 describes the structured `fix` object.

## Decision

### One error object

1. Each error and each warning in a Weavon structured output is a diagnostic. A diagnostic is the object of this record. No command has a second error form.
2. A command that fails writes the root object `"weavon.diagnostics"` of [0003](0003-stability.md), with the diagnostic of the error in the field `diagnostics`. The stream and the exit code stay as they are today.
3. A `weavon mcp` tool that fails sets `isError` to `true` and puts the root object `"weavon.diagnostics"` into `structuredContent`, by rule 9 of [0003](0003-stability.md).

### Fields

4. Version `"1.0"` of the schema `"weavon.diagnostics"` gives each diagnostic these fields.

   | Field | Required | JSON type | Content |
   | --- | --- | --- | --- |
   | `code` | Yes | string | The stable code of the problem, by rule 5 |
   | `severity` | Yes | string | `"error"`, `"warning"`, `"info"` or `"hint"` |
   | `message` | Yes | string | The text for a person. It can change in each release. |
   | `loc` | No | string | The part of the input, by rule 7 |
   | `fix` | No | object | The change that removes the problem, by rule 9 |
   | `location` | Yes, as today | object or `null` | As today |
   | `secondary` | Yes, as today | array | As today. Each item also has `loc` when the item has a part of the input. |
   | `help` | Yes, as today | string or `null` | As today. When the diagnostic has `fix`, `help` holds the same text as `fix.text`. |
   | `suggestion` | Yes, as today | string or `null` | As today. When `fix` has `replace` or `to`, `suggestion` holds the same text. |

   A diagnostic with no `fix` gives `help` and `suggestion` as today, as a text or as `null`. `location`, `secondary`, `help` and `suggestion` stay with the form of today until major version 2 of the schema, by rule 7 of [0003](0003-stability.md).

### Code

5. A program decides what to do from `code`, not from `message`. A code keeps its meaning. A code keeps its text in each minor version. A new code can come in a minor version, by rule 5 of [0003](0003-stability.md).
6. Each code of today keeps its text. A new code uses the form of its group. For example, a new lint rule gets the letter `W` and three digits, and a new error of a run gets the prefix `E_`.

### Loc

7. `loc` is a text that a command of [0001](0001-commands.md) takes back as input. It has one of two forms.
   - A locator of [0002](0002-locators.md), when the problem is in one part of the input file. For example, `report.pdf#p12/b3`, `notes.md#b12` and `book.xlsx#Sales/A1:F40`.
   - The path of the input file, as the user gave it, when the problem concerns the whole file. For example, `E_IO` for a missing file `notes.md` has the `loc` `notes.md`.
8. A diagnostic about an option or about the command line has no `loc`. When a diagnostic has a `location` and a `loc`, both name the same place. `location` gives the lines and the columns, and `loc` gives the block.

### Fix

9. `fix` has these fields.

   | Field | Required | JSON type | Content |
   | --- | --- | --- | --- |
   | `text` | Yes | string | One sentence that tells the user what to do |
   | `kind` | No | string | `"edit"` or `"argument"`, when a program can apply the change with no person |
   | `replace` | With `"edit"` | string | The text that replaces the source range of `location` |
   | `from` | With `"argument"` | string | One whole argument of the command line, as the user typed it |
   | `to` | With `"argument"` | string | The argument that replaces `from` |

10. Weavon writes `fix` only when the change removes the problem in the next run. When Weavon knows no such change, the diagnostic has no `fix`. For example, `E_IO` for a missing input file has no `fix`, because Weavon cannot know the correct path. The PDF reader writes `W_PDF_STREAM_SKIPPED` when it skips a content stream of a page because the stream does not decode. This warning also has no `fix`.

    A fix with no `kind` is for a person. For example, when Weavon cannot find the program that `--pdf-engine` names, the diagnostic has the code `E_PDF_PROGRAM_NOT_FOUND`. It has no `loc`, because the problem is not in the input. Its `fix` has only `text`, "Use `--pdf-engine=embedded` to make the PDF with the built-in engine, which needs no TeX."
11. Weavon writes `"edit"` only when the diagnostic has a `location`. For example, `W005` for the link `[the title](#titel)`, in a document whose only identifier is `title`, has a `location` for the text `#titel` and the suggestion `#title`. Its `fix` has the `kind` `"edit"` and the `replace` text `#title`. Weavon writes `"argument"` only when exactly one argument of the command line is equal to `from`. For example, `weavon in.md -t htlm` gives this diagnostic.

    ```json
    {
      "code": "E_UNKNOWN_WRITER",
      "severity": "error",
      "message": "Unknown output format 'htlm'",
      "fix": {
        "text": "Use the output format html.",
        "kind": "argument",
        "from": "htlm",
        "to": "html"
      }
    }
    ```

    The keys of today are left out of this example.

### Registered `E_` error codes

12. Each existing `E_` code keeps its name and meaning.
    - Compatibility mode codes (`PANDOC_EXIT_CODES` in `crates/weavon-core/src/error.rs`, 34 codes) are `E_IO`, `E_FAIL_ON_WARNING`, `E_APP`, `E_TEMPLATE`, `E_OPTION`, `E_FORMAT`, `E_UNKNOWN_READER`, `E_UNKNOWN_WRITER`, `E_UNSUPPORTED_EXTENSION`, `E_CITEPROC`, `E_BIBLIOGRAPHY`, `E_EPUB_SUBDIRECTORY`, `E_PDF`, `E_XML`, `E_PDF_PROGRAM_NOT_FOUND`, `E_HTTP`, `E_SHOULD_NEVER_HAPPEN`, `E_SOME`, `E_PARSE`, `E_MAKE_PDF`, `E_SYNTAX_MAP`, `E_FILTER`, `E_LUA`, `E_NO_SCRIPTING_ENGINE`, `E_MACRO_LOOP`, `E_UTF8_DECODING`, `E_IPYNB_DECODING`, `E_UNSUPPORTED_CHARSET`, `E_INPUT_NOT_TEXT`, `E_COULD_NOT_FIND_DATA_FILE`, `E_COULD_NOT_FIND_METADATA_FILE`, `E_RESOURCE_NOT_FOUND`, `E_NO_TEMPLATE`, and `E_FATAL`.
    - Native command and MCP codes (`NATIVE` in `crates/weavon-server/src/mcp/tools/error_codes.rs`, 31 codes) are `E_ADDRESS`, `E_ADDRESS_STALE`, `E_AMBIGUOUS`, `E_AMBIGUOUS_LOCATOR`, `E_BUSY`, `E_CANCELLED`, `E_CAPABILITY_MISSING`, `E_CHECK`, `E_CONFLICT`, `E_EXISTS`, `E_INPUT`, `E_INTERNAL`, `E_INVALID_LOCATOR`, `E_INVALID_VALUE`, `E_LIMIT`, `E_NO_MATCH`, `E_NOT_FOUND`, `E_OCR_FAILED`, `E_OCR_PACK_MISSING`, `E_OCR_PACK_REFUSED`, `E_OUTPUT`, `E_PARTIAL`, `E_PASSWORD`, `E_PERMISSION`, `E_SANDBOX`, `E_TIMEOUT`, `E_TOOL_MISSING`, `E_UNFILLED_PLACEHOLDER`, `E_UNSUPPORTED_EDIT`, `E_USAGE`, and `E_VERIFY_FAILED`.
    - Spine and document edit codes (`crates/weavon-core/src/spine.rs` and `crates/weavon-office/src/edit/types.rs`) add `E_LOCATOR_NOT_FOUND`, `E_INVALID_LOCATOR`, `E_AMBIGUOUS_LOCATOR`, `E_NOT_FOUND`, `E_INVALID_VALUE`, `E_UNSUPPORTED_EDIT`, `E_UNFILLED_PLACEHOLDER`, `E_CAPABILITY_MISSING`, and `E_VERIFY_FAILED`.
    - Signed pack codes (`crates/weavon-core/src/pack/error.rs`) add `E_PACK_FORMAT`, `E_PACK_HASH`, `E_PACK_INDEX`, `E_PACK_LICENCE`, `E_PACK_LIMIT`, `E_PACK_NOT_FOUND`, `E_PACK_REVOKED`, `E_PACK_ROLLBACK`, `E_PACK_SIGNATURE`, and `E_PACK_UNKNOWN_KEY`.
    - Format and feature codes (`crates/weavon/src/include.rs`, `crates/weavon/src/include/`, `crates/weavon/src/citations_lock.rs`, `crates/weavon/src/fmt.rs`, `crates/weavon-latex-reader/src/lib.rs`, `crates/weavon-archive/src/cfb/error.rs`, `crates/weavon-archive/src/message/error.rs`, and `crates/weavon-pdf/`) add `E_INCLUDE_BUDGET`, `E_INCLUDE_CYCLE`, `E_INCLUDE_DEPTH`, `E_INCLUDE_DIRECTIVE`, `E_INCLUDE_OUTSIDE_ROOT`, `E_INCLUDE_READ`, `E_CITATION_FETCH`, `E_CITATION_LOCKFILE`, `E_CITATION_NETWORK`, `E_CITATION_UNLOCKED`, `E_FMT_AST_MISMATCH`, `E_LATEX_MACRO_LIMIT`, `E_MESSAGE_LIMIT`, `E_PDF_FALLBACK_DOCUMENT`, `E_PDF_FONT_BITMAP_ONLY`, `E_PDF_PDFA_ATTACHMENT_NONCOMPLIANT`, `E_PDF_PDFA_CMYK_ATTACHMENT`, `E_CFB_LIMIT`, `E_CFB_MALFORMED`, `E_CFB_NOT_A_STREAM`, `E_CFB_NOT_COMPOUND_FILE`, `E_CFB_NOT_FOUND`, and `E_CFB_UNSUPPORTED_VERSION`.

    The CLI also builds a code for each failed PDF compliance check in `crates/weavon-cli/src/convert/pdf_output.rs`. It replaces dots in the check identifier with underscores, converts ASCII letters to uppercase, and prefixes the result with `E_PDF_CHECK_`.

13. Resolution, policy, spreadsheet evaluation, amendment, cache, and numeric verification commands reuse `E_AMBIGUOUS`, `E_NO_MATCH`, `E_ADDRESS_STALE`, and `E_CHECK` with their existing meanings. This record reserves the following codes under rule 5.

    | Code | Meaning |
    | --- | --- |
    | `E_SIGNATURE_FORBIDDEN` | Target is a signature line, initials box, or notary block that automation never fills |
    | `E_ATTESTATION_REQUIRED` | Target is a signature, date signed, attestation, or consent field that requires human execution |
    | `E_POLICY_DENIED` | Operation is blocked by scope guard or caller policy |
    | `E_FORMULA_BUDGET` | Spreadsheet evaluator hit its cell or step limit, so dependent values are invalid |
    | `E_FORMULA_UNEVALUATED` | Workbook contains an unsupported function, volatile external link, dependency cycle, or upstream formula error |
    | `E_STALE_CACHE` | A cached formula result or derived analysis artifact is stale and cannot be trusted without recalculation |
    | `E_SOURCE_MISSING` | A required input document, answer record, prior-period series, or review merge base is missing |
    | `E_AMENDMENT_ORDER` | Amendment effective date, sequence index, or prerequisite clause conflicts with revision history |
    | `E_CHANCE_RATE` | Candidate formula or numeric link exceeds the allowed random collision rate |
    | `E_TRUTH_DISCREPANCY` | Checked numeric relation disagrees with a stated value beyond tolerance |

    When a command starts using a reserved code, add it to the `NATIVE` test list in `crates/weavon-server/src/mcp/tools/error_codes.rs`. Add its default fix to `crates/weavon-data/data/cold/error_fixes.txt`.

## Reasons

- One error object gives each program one parser for all commands and for MCP.
- `code` tells a program which problem it has, `loc` tells it where the problem is, and `fix` tells it which change removes the problem.
- A program that reads `message` breaks when the text changes. A stable `code` lets the text improve in each release.
- A locator of [0002](0002-locators.md) names a place in each format, also a PDF page and a cell range. Lines and columns name a place only in a text source.
- A `loc` that a command takes back as input lets a program run `weavon read` on the place of the problem with no conversion.
- A `kind` lets a program apply a fix with no person, and only when Weavon knows the exact target. `"edit"` uses the range of `location`. `"argument"` uses one whole argument, so the program changes no other argument.
- A fix that does not remove the problem makes a program loop. Rule 10 stops the loop.
- The keys of today stay until major version 2, so a program that reads `help` or `suggestion` today does not break.
- The codes of today stay, because a new text for a code is a removal and needs a major version by [0003](0003-stability.md).
- Distinct refusal codes for attestation, policy, stale caches, unevaluated formulas, and amendment ordering let callers tell a retryable revision error apart from a permanent policy stop without parsing message text.

## Rejected options

- **One code form for all codes, for example `E_BROKEN_ANCHOR`.** Each lint rule would get a new code text, and each program that reads the lint codes of today would break.
- **`loc` as lines and columns.** A PDF page, a slide and a spreadsheet cell have no line.
- **`loc` as an object with `page`, `block` and `cell` fields.** A program could not give it back to a command. The locator grammar of [0002](0002-locators.md) already names each part as one text.
- **A new field name `location` with the new form.** The key `location` has a different form today, and a new form needs a major version.
- **`fix` as one text.** A program cannot apply a text with no target.
- **`fix` as a corrected command line.** An MCP tool has no command line, and a shell quotes arguments in different ways.
- **A list of fixes.** Each diagnostic of today has at most one suggestion. A list would add a choice that no program can make with no person.
- **Remove `help` and `suggestion` at `"1.0"`.** A program that reads them today would break.
- **A second error form for MCP.** A client would need two parsers for one error.
- **One shared `E_REFUSED` code for all resolution failures.** A caller could not distinguish a retryable stale revision (`E_ADDRESS_STALE`) from a permanent attestation refusal (`E_ATTESTATION_REQUIRED`) without parsing human text.

## Not decided

- **The fix for an MCP tool argument.** An MCP tool takes JSON parameters and not a command line. The owner decides if `"argument"` gets a form with the parameter name, or if an MCP tool gives `fix.text` only.
- **The exit codes.** The exit code of each error stays as it is today. The owner decides if a record lists the exit code of each `E_` code.

## Later records

Run `weavon help exit-codes` to list the exit codes. The proposed `weavon help codes` topic would also explain the diagnostic identifiers.
