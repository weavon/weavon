# 0003. Stability of structured output

Status. Accepted. Recorded on 2026-12-09, accepted on 2026-12-10. Each rule in it is a promise to the programs that read Weavon output.

## Context

Programs read the structured output of Weavon. Examples are the JSON output of the commands, the chunks and the `bbox` values of [0002](0002-locators.md), and the results of the `weavon mcp` tools. A program that reads this output breaks when a field changes its meaning, or when the program must guess the coordinate system of a box.

When this record was written, on 2026-12-09, the outputs on `origin/main` had these forms.

| Output | Root on 2026-12-09 | Version on 2026-12-09 |
| --- | --- | --- |
| `weavon chunk`, `weavon extract` with chunks | One JSON object on each line, with the keys `index`, `heading_path`, `markdown`, `token_estimate`, `char_count`, `block_start`, `block_end` and `metadata` | None |
| `weavon lint --diagnostics json`, `weavon check --format json`, `--diagnostics=json` | A JSON array of diagnostics | None |
| `weavon audit --format json` | A JSON object | `"version": 1`, a JSON integer |
| `weavon inspect --json` | A JSON object | None |
| `weavon extract --format json` | A JSON object | None |
| `weavon redact --report json` | A JSON object | None |
| `weavon doctor --json` | A JSON object | None |
| `weavon merge --json` | A JSON object | None |
| `weavon build --diagnostics json`, and a conversion with `--output-dir` | A JSON object, the summary of the batch | None |
| `weavon diff -t json`, and a conversion with `-t json` | Pandoc JSON | `pandoc-api-version` |
| The result of a `weavon mcp` tool | `{"content": [...], "isError": ...}`, with the output as text in `content` | None |
| `weavon lsp` | The messages of the Language Server Protocol | The protocol version |

At that date, none of these outputs had a box, `coord_origin`, or a page height. The rules below define the target formats.

## Decision

### Scope

1. A Weavon structured output is a JSON or JSON Lines output whose schema Weavon defines. These outputs are not Weavon structured outputs, and they get none of the fields of this record:
   - Pandoc JSON (`-t json`, the JSON that `--filter` sends and receives, and the Lua API), because compat mode must give the same bytes as Pandoc
   - SARIF output, because SARIF has its own `version` field
   - the input schema of an MCP tool, because it describes the input
   - the messages of `weavon lsp`, because the Language Server Protocol defines them

### Root and version

2. The root of each structured output is a JSON object. In JSON Lines output, each line is a JSON object.
3. Each root object has the field `schema`, a string that names the schema, and the field `schema_version`. The value of `schema_version` is a JSON string `"MAJOR.MINOR"`. The first value is `"1.0"`. In JSON Lines output, each line holds both fields.

   | Output | `schema` | Change from today at `"1.0"` |
   | --- | --- | --- |
   | Chunks | `"weavon.chunk"` | Rule 6 |
   | Diagnostics of `lint`, `check` and `--diagnostics=json` | `"weavon.diagnostics"` | The root array becomes the field `diagnostics` of the root object. Each diagnostic keeps its keys. |
   | `weavon audit` | `"weavon.audit"` | The two fields are added. `"version": 1` stays, with the same meaning as the major version, until major version 2. |
   | `weavon inspect --json` | `"weavon.inspect"` | The two fields are added |
   | `weavon extract --format json` | `"weavon.extract"` | The two fields are added |
   | `weavon redact --report json` | `"weavon.redact"` | The two fields are added |
   | `weavon doctor --json` | `"weavon.doctor"` | The two fields are added |
   | `weavon merge --json` | `"weavon.merge"` | The two fields are added |
   | The batch summary of `build` and `--output-dir` | `"weavon.batch"` | The two fields are added |

   [0001](0001-commands.md) gives the new command of each old name. The `schema` of an output stays the same when its command gets a new name.

4. Each schema has its own version. A new version of one schema does not change the version of a different schema.
5. A minor version can add a field or a value of an enum field. These changes need a new major version: the removal or the new name of a field, a new JSON type of a field, and a new meaning of a field or of a value. A program ignores an unknown field, and treats an unknown enum value as unknown. For example, a new `severity` value or a new `audit` code can come in a minor version.
6. Version `"1.0"` of the chunk schema has the fields of [0002](0002-locators.md). It changes each key of today in this way. The release notes of that release name each change.

   | Key today | At `"1.0"` |
   | --- | --- |
   | `index` (integer) | Replaced by `id` (string) |
   | `markdown` | Replaced by `text` |
   | `token_estimate` | Replaced by `tokens` |
   | `heading_path` | Kept |
   | `metadata` | Kept |
   | `char_count` | Removed. Count the characters of `text` |
   | `block_start`, `block_end` | Removed. See `address` |

7. From version `"1.0"` of a schema, an optional new field with no value is absent. It is never `null`. For example, a chunk of a format with no fixed pages has no `page` field. A field that printed `null` on `origin/main` on 2026-12-09 keeps that form until the next major version of its schema. These fields are:
   - `location`, `help` and `suggestion` of a diagnostic, and `location` of each item of its `secondary` list
   - `subject`, `node_path`, `node_kind` and `location` of an event of `weavon audit`
   - `config` and `sniffed` of `weavon inspect --json`
   - `language` of each item of `code_blocks` of `weavon extract --format json`
   - `config`, `pandoc_on_path` and each value of `pdf_engines` of `weavon doctor --json`

   A program treats an absent field and `null` in the same way.
8. The tables of [0002](0002-locators.md) and of this record give the JSON type of each field. `schema`, `schema_version`, `coord_origin`, `id`, `text` and `address` are strings. `page`, `page_end` and `tokens` are integers. `bbox` is an array of 4 numbers. `page_width` and `page_height` are numbers.
9. The result of a `weavon mcp` tool puts the root object of the output into `structuredContent`, as the Model Context Protocol defines it. `content` holds the same object as JSON text. The fields of this record are in that object, not on the envelope of the result.

### Boxes

10. An output that holds a box has the field `coord_origin`. An output with no box has no `coord_origin`, also when the document has no page. In JSON Lines output, each line with a box holds `coord_origin`.
11. `coord_origin` has two values, `"top-left"` and `"bottom-left"`. Weavon prints `"top-left"`. The value does not change in a minor version.
12. A `bbox` is the array `[x0, y0, x1, y1]` in points (1/72 inch), with `x0 <= x1` and `y0 <= y1`. The point (0, 0) is the corner of the crop box of the page after the page rotation (`/Rotate`), at the place that `coord_origin` names. With `"top-left"`, `(x0, y0)` is the top-left corner of the box, and `y` grows down the page.
13. Each object with a `bbox` also has `page_width` and `page_height`, the size of the crop box after the rotation, in points. A program uses `page_height` to change a `"bottom-left"` box to `"top-left"`.

### Pages and blocks

14. Each page number in a structured output is the position of the page in the original file, also when the user selects pages with `--pages`. For example, with `--pages 5-7`, the first page of the output has `page` 5. There is no separate field for the original page.
15. A block number `bM` of [0002](0002-locators.md) is stable only for one version of the block division of Weavon. Each output that prints a block locator has the field `segmentation_version`, a string. A program that stored a block locator compares this field with the value that it stored. A different value means that the block numbers can be different.

## Reasons

- Pandoc JSON has its own version field (`pandoc-api-version`). A new field would change the bytes that compat mode must keep.
- `schema_version` lets a program refuse an output that it cannot read, before it reads a wrong value.
- A JSON number loses the minor version. `1.10` as a number reads as `1.1`. A string keeps it.
- A later minor version only adds fields and enum values, and a program ignores what it does not know. So a program that reads one minor version can read each later minor version of the same major version.
- A JSON array cannot hold a field. An object root gives each output a place for `schema` and `schema_version`.
- A version for each schema lets the chunk schema change without a new version of the diagnostics.
- `"version": 1` of `weavon audit` stays, so a program that reads it today does not break.
- `structuredContent` is the field of the Model Context Protocol for a JSON result. A client reads it with no second parse.
- One rule for a missing value gives a program one test. A program that treats absent and `null` in the same way reads both the old and the new fields.
- A program that reads one line of JSON Lines, for example after `head` or `grep`, still sees the version.
- The chunk names of today do not match the locator grammar. Version `"1.0"` is the one point where the names can change, because no program reads version `"1.0"` yet.
- PDF puts the origin of the page at the bottom left. Image tools, hOCR and most extraction tools put it at the top left. `coord_origin` makes the system of each box explicit, so no program must guess. A field on an output with no box would carry no information.
- The current JSON of Weavon writes multi-word values in kebab-case, for example the codes of `weavon audit` (`"metadata-dropped"`). `"top-left"` follows that form.
- Points, the crop box and the rotation are the three facts that a program needs to draw a box on the page that a viewer shows. The page height lets a program change the origin.
- `segmentation_version` tells a program that a stored block locator can point at a different block.
- A page number that starts again at 1 after `--pages` would point at a different page of the original file.

## Rejected options

- **No version field, and the Weavon release as the version.** Many releases do not change a schema, and a program cannot read the release from the output.
- **`schema_version` as a JSON number.** As a number, the version after `1.9` would lose its last zero, so `1.10` would read as `1.1`.
- **The fields in Pandoc JSON.** Compat output would differ from Pandoc.
- **One header line for JSON Lines.** A program that reads only some lines would not see the version.
- **`coord_origin` on each output.** An output with no box would carry a field with no meaning.
- **A fixed coordinate origin that only the documents give.** A program that reads only the output cannot see the rule.
- **`"top_left"` instead of `"top-left"`.** Weavon uses hyphens in JSON values. Using `_` here would also require a change to the `audit` codes.
- **Removal of a field in a minor version.** A program that reads the field would break with no warning.
- **`schema_version` on each element of a root array.** An empty array would have no version.
- **One version for all schemas.** A change of one schema would give each other schema a new version with no change.
- **The removal of `"version"` from `weavon audit` at `"1.0"`.** A program that reads it today would break.
- **The fields on the envelope of an MCP result.** The envelope belongs to the protocol, and a client would read the output in two places.
- **A separate field `original_page`.** Two page fields would need a rule for when they differ. Each page number counts in the original file.
- **Page numbers counted from the first selected page.** They do not name the page in the original file.

## Later records

A later record decides how an index stores the segmentation version and when it rebuilds.
