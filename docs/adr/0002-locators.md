# 0002. Locators

Status. Accepted. Recorded on 2026-12-09, accepted on 2026-12-10. It binds the locators that users and agents type.

## Context

A locator is a short text that names one part of a document. The `read`, `grep`, `extract` and `index` commands of [0001](0001-commands.md) print locators and take them as input. Each chunk that `extract` writes holds one locator. One grammar must serve each of these places, so that a locator that one command prints works as input to a different command.

When this record was written, on 2026-12-09, no command on `origin/main` printed or read a locator. `weavon chunk` and `weavon extract` wrote chunks with no address. Each rule of this record was the target. [`NATIVE_FEATURES.md`](../NATIVE_FEATURES.md) tells which commands print and read locators now.

## Decision

1. A locator is `PATH#PART`. `PATH` is the file. `PART` has one of these forms.

   | Form | Example | What it selects | Formats |
   | --- | --- | --- | --- |
   | `pN` | `report.pdf#p12` | Page `N` of the file | Fixed pages |
   | `pN/bM` | `report.pdf#p12/b3` | Block `M` on page `N` | Fixed pages |
   | `bM` | `notes.md#b12` | Block `M` of the whole document | Flow formats (rule 10) |
   | `hNUMBER` | `contract.pdf#h4.2` | The section of the heading or clause with the number `NUMBER` | Each format with headings |
   | `SHEET/CELL:CELL` | `book.xlsx#Sheet1/B4:F20` | The cell range from the first cell to the second cell on the sheet `SHEET` | Spreadsheets |

### Grammar

2. This grammar, in the ABNF notation of RFC 5234, defines a locator. ABNF strings are not case-sensitive, so the grammar gives each letter as a code.

   ```abnf
   locator    = path "#" part
   path       = 1*( escape / path-char )
   path-char  = %x20-22 / %x24-7E / UTF8-non-ascii          ; not a control character and not "#"
   escape     = "%23" / "%25"                               ; "#" and "%"
   part       = page / block / doc-block / heading / range / pdf-page
   page       = %x70 number                                 ; "p"
   block      = %x70 number "/" %x62 number                 ; "p" N "/b" M
   doc-block  = %x62 number                                 ; "b"
   heading    = %x68 clause                                 ; "h"
   clause     = number *( "." number )
   range      = sheet "/" cell ":" cell
   sheet      = 1*( escape / sheet-char )
   sheet-char = %x20-22 / %x24-29 / %x2B-2E / %x30-39 / %x3B-3E / %x40-5A / %x5E-7E / UTF8-non-ascii
   cell       = 1*3upper number                             ; column, then row
   upper      = %x41-5A                                     ; "A" to "Z"
   number     = %x31-39 *%x30-39                            ; ASCII digits, no leading zero, not 0
   pdf-page   = %x70.61.67.65 "=" number *( "&" 1*pdf-param-char )   ; "page=N", RFC 8118
   pdf-param-char = %x25 / %x30-39 / %x41-5A / %x61-7A / "=" / "," / "." / "-"
   ```

   `UTF8-non-ascii` is each character above U+007F, in UTF-8. `sheet-char` excludes the characters that Excel refuses in a sheet name (`\ / ? * [ ] :`), and also `#`. The text `%23` and `%25` also matches `path-char` or `sheet-char` three times. The parser reads from left to right, and at each `%` an escape wins. So each string has one reading.

3. A locator holds exactly one `#`. `PATH` is the text before it, and `PART` is the text after it.
4. In the path and in the sheet name of a locator, `%23` is `#` and `%25` is `%`. These are the only escapes. A `%` that `23` or `25` does not follow is a literal `%`. For example:
   - `notes%232.pdf#p3` is page 3 of the file `notes#2.pdf`.
   - `rate% list.pdf#p1` is page 1 of the file `rate% list.pdf`.
   - `book.xlsx#Q1%232026/A1:B2` is the range `A1:B2` on the sheet `Q1#2026`.
   - A name that holds the text `%23` or `%25` writes its `%` as `%25`. So page 1 of the file `a%23b.pdf` is `a%2523b.pdf#p1`.

   Weavon prints each `#` of a name as `%23` and each `%` of a name as `%25`.
5. A command that takes a locator reads an argument with a `#` as a locator. An argument with no `#` is a plain path. The command never decodes a plain path. So `rate% list.pdf` and `note%230.pdf` name the files with exactly those names. When the text after the `#` is not a valid `PART`, the command refuses the argument. It does not read the argument as a file name. For example, `report.pdf#p0` and `book.xlsx#Sheet1!B4:F20` are errors.
6. Spaces and characters above U+007F are written as they are, with no escape. The shell needs quotes for spaces, for example `weavon read "book.xlsx#Sales Q1 2026/A1:Z99"`. A locator that holds a control character (U+0000 to U+001F, or U+007F) is an error. This rule does not apply to a plain path.

### Pages and blocks

7. Page numbers and block numbers count from 1. A number has ASCII digits only, and no leading zero. So `p0`, `b0`, `p012` and `p１２` are errors.
8. `N` is the position of the page in the file, not the page label that the page prints.
9. `pN` and `pN/bM` are valid only on a format with fixed pages: PDF, and PPTX with one page for each slide. So `deck.pptx#p3` is slide 3. On each other format, Weavon refuses `pN` and `pN/bM`. The error message suggests `bM` or `hNUMBER`, or `SHEET/CELL:CELL` on a spreadsheet.
10. `bM` is valid only on a flow format. A flow format has no fixed pages and is not a spreadsheet, for example Markdown, HTML, DOCX, ODT, EPUB, CSV and JSON Lines. `bM` counts the top-level blocks of the whole document in reading order. In CSV and JSON Lines, each row is one block. On a format with fixed pages, Weavon refuses `bM` and suggests `pN/bM`. On a spreadsheet (XLSX or ODS), Weavon refuses `bM` and suggests `SHEET/CELL:CELL`.
11. A block number depends on how the reader divides the document into blocks. The number `M` of `bM` and of `pN/bM` stays the same for the same input and the same version of that division. [0003](0003-stability.md) tells how a program finds out that the division changed.
12. Weavon accepts `page=N` as input, as the PDF media type defines it in RFC 8118, on each format with fixed pages. Weavon prints the same page as `pN`. Weavon ignores the other parameters of RFC 8118 after `&`, for example `zoom`. `page=N` does not take `/bM`. For example, `report.pdf#page=12&zoom=50` gives `report.pdf#p12`, and `report.pdf#page=12/b3` is an error.
13. `--pages` takes page positions in the count of `pN`. It takes a number, a range `N-M`, and a list of these, separated by commas. For example, `--pages 5-7` and `--pages 1,3,5-7`. A locator in the output of a command with `--pages` names the page in the original file. With `--pages 5-7`, the first page of the output is `p5`, not `p1`.

### Headings and clauses

14. `hNUMBER` matches the number that a heading or a clause shows in the document. It does not match the same text in body text. `NUMBER` has ASCII digits and dots only. Each part between two dots starts at 1 and has no leading zero.
15. Weavon compares a number part by part, as integers. So `h2.10` matches the clause 2.10 and not the clause 2.1. A dot at the end of the shown number does not count. For example, a heading that shows "4.2." has the locator `h4.2`. A locator that ends with a dot is an error.
16. A heading that shows no number, or a number with letters (for example "A.1" or "IV"), has no `hNUMBER` locator. Its locator is `bM`, or `pN/bM` on a format with fixed pages.
17. The section of a heading is the heading and the content under it, up to the next heading of the same level or a higher level. For example, when the headings 4, 4.1, 4.2 and 5 have the levels 1, 2, 2 and 1, `h4` holds the clauses 4.1 and 4.2, and it stops at heading 5.
18. When a number matches two or more headings, Weavon refuses the locator. The error message lists the `bM` locator of each candidate, or the `pN/bM` locator on a format with fixed pages. For example, a contract with the clause 1.1 in the body and a clause 1.1 in a schedule gives two candidates.

### Cell ranges

19. A cell range uses `/` between the sheet and the cells. It does not use `!`.
20. A cell is one to three upper-case column letters, from `A` to `XFD`, and then a row number from 1 to 1048576. Lower-case letters, `$`, row 0, a column with no row (`A:C`) and a row with no column (`1:5`) are errors.
21. The first cell is the top-left cell of the range, and the second cell is the bottom-right cell. A reversed range, for example `B2:A1`, is an error. One cell is the range `C2:C2`.
22. A sheet name has at least one character. `book.xlsx#/A1:B2` is an error. A cell range is valid only on a spreadsheet, which is XLSX or ODS.

### Shell use

23. `#` needs no quotes in bash and in zsh with its default options. In zsh with the option `EXTENDED_GLOB`, an unquoted `#` is a pattern character. The documents show the locator in quotes for that case, for example `weavon read "report.pdf#p12"`.

### Chunks

24. `--tokens N` is the size limit of a chunk. `--max-tokens`, the current name, stays as a hidden alias of `--tokens`. There is no option `--budget`.
25. The field `address` of a chunk is a locator that works as input. It names the first block of the chunk.

   | Format family | `address` | Example |
   | --- | --- | --- |
   | Fixed pages: PDF, PPTX | `pN/bM` of the first block. A chunk that continues on a later page keeps the address of its first block, and `page_end` gives its last page. | `report.pdf#p4/b7` |
   | Flow formats other than CSV and JSON Lines: Markdown, HTML, DOCX, ODT, EPUB and the other text formats | `bM` of the first block | `notes.md#b12` |
   | Spreadsheets: XLSX, ODS | `SHEET/CELL:CELL` of the cells of the chunk | `book.xlsx#Sales/A1:F40` |
   | CSV and JSON Lines | `bM`, with one block for each row | `rows.csv#b200` |

   The address never uses `hNUMBER`, because a heading number can be absent or match two headings. `heading_path` gives the headings.

26. A chunk has these fields. [0003](0003-stability.md) gives the JSON rules of each field.

   | Field | Required | JSON type | Content |
   | --- | --- | --- | --- |
   | `schema`, `schema_version` | Yes | string | The schema `"weavon.chunk"` and its version, by [0003](0003-stability.md) |
   | `id` | Yes | string | The identifier of the chunk. It is different for each chunk of one output, and the same for the same input and the same options. |
   | `text` | Yes | string | The text of the chunk |
   | `address` | Yes | string | The locator of the first block of the chunk, by rule 25 |
   | `tokens` | Yes | integer | The token count of `text`, in the count that `--tokens` limits |
   | `source_path` | Yes | string | The path of the source file |
   | `page` | Only on a format with fixed pages | integer | The first page of the chunk in the original file |
   | `page_end` | Only when the chunk continues on a later page | integer | The last page of the chunk in the original file |
   | `bbox` | No | array of 4 numbers | The box of the chunk on its page, in the form of [0003](0003-stability.md) |
   | `coord_origin` | Only with `bbox` | string | `"top-left"` or `"bottom-left"`, the corner of the page at the point (0, 0) of `bbox`. In JSON Lines output, each line with a box holds `coord_origin`. An output with no box has no `coord_origin`, also when the document has no page. By [0003](0003-stability.md) |
   | `heading_path` | No | array of strings | The heading texts from the top level down to the section of the chunk |
   | `page_width`, `page_height` | Only with `bbox` | number | The size of the page of `bbox`, in the form of [0003](0003-stability.md) |
   | `segmentation_version` | When `address` holds a block number | string | The version of the block division that gives the block numbers of `address`, by [0003](0003-stability.md) |
   | `metadata` | No | object | The metadata of the source document, as `weavon chunk` writes it today |

### Test vectors

27. Each row of this table gives one input and exactly one result.
   - For an input with a `#`, the result is a path and a part, or an error. The path is decoded. The part is the form that Weavon prints.
   - For an input with no `#`, the result is a plain path. The Path column holds the input with no change (rule 5), and the Part and Error columns are empty.
   - The Input and Path columns write a control character as `\uXXXX`, for example `\u0009` for a tab.

   A parser test reads this table. `tools/check_adrs.py` checks that each row follows these rules.

   | Input | Path | Part | Error |
   | --- | --- | --- | --- |
   | `report.pdf#p12` | `report.pdf` | `p12` |  |
   | `report.pdf#p12/b3` | `report.pdf` | `p12/b3` |  |
   | `notes.md#b12` | `notes.md` | `b12` |  |
   | `deck.pptx#p3` | `deck.pptx` | `p3` |  |
   | `deck.pptx#page=3` | `deck.pptx` | `p3` |  |
   | `report.pdf#page=12&zoom=50` | `report.pdf` | `p12` |  |
   | `report.pdf#page=12&nameddest=sec%201` | `report.pdf` | `p12` |  |
   | `report.pdf#page=12/b3` |  |  | `page=N` does not take `/bM` |
   | `report.pdf#p0` |  |  | Page numbers count from 1 |
   | `report.pdf#p012` |  |  | A number has no leading zero |
   | `report.pdf#p１２` |  |  | A number has ASCII digits only |
   | `report.pdf#P12` |  |  | Not a valid part. The page form uses a lower-case `p` |
   | `report.pdf#p1/b01` |  |  | A number has no leading zero |
   | `report.pdf#b12` |  |  | PDF has fixed pages. Use `pN/bM` |
   | `report.pdf#` |  |  | Not a valid part. The part is empty |
   | `notes.docx#p2` |  |  | DOCX has no fixed pages. Use `bM` or `hNUMBER` |
   | `notes#p3` | `notes` | `p3` |  |
   | `dir/sub#p1/b2` | `dir/sub` | `p1/b2` |  |
   | `notes%232.pdf#p3` | `notes#2.pdf` | `p3` |  |
   | `日本語%231.pdf#p4` | `日本語#1.pdf` | `p4` |  |
   | `日本語#1.pdf#p4` |  |  | A locator holds exactly one `#`. Write `#` in a name as `%23` |
   | `rate%25.md#b1` | `rate%.md` | `b1` |  |
   | `rate%.md#b1` | `rate%.md` | `b1` |  |
   | `rate% list.pdf#p1` | `rate% list.pdf` | `p1` |  |
   | `a%2523b.pdf#p1` | `a%23b.pdf` | `p1` |  |
   | `a%2.pdf#p1` | `a%2.pdf` | `p1` |  |
   | `a%%25.pdf#p1` | `a%%.pdf` | `p1` |  |
   | `a\u0009b.pdf#p1` |  |  | A locator holds no control character |
   | `report.pdf#p1\u000A` |  |  | A locator holds no control character |
   | `a\u007Fb.md#b1` |  |  | A locator holds no control character |
   | `rate% list.pdf` | `rate% list.pdf` |  |  |
   | `note%230.pdf` | `note%230.pdf` |  |  |
   | `rate%25.md` | `rate%25.md` |  |  |
   | `a\u0009b.pdf` | `a\u0009b.pdf` |  |  |
   | `file#h1.pdf` |  |  | Not a valid part. A clause number has digits and dots only |
   | `contract.pdf#h4.2` | `contract.pdf` | `h4.2` |  |
   | `minutes.pdf#h2.10` | `minutes.pdf` | `h2.10` |  |
   | `contract.pdf#hA.1` |  |  | Not a valid part. A clause number has digits and dots only |
   | `contract.pdf#h0` |  |  | Each part of a clause number starts at 1 |
   | `contract.pdf#h1.` |  |  | A clause number does not end with a dot |
   | `book.xlsx#Sheet1/B4:F20` | `book.xlsx` | `Sheet1/B4:F20` |  |
   | `book.xlsx#Totals/C2:C2` | `book.xlsx` | `Totals/C2:C2` |  |
   | `book.xlsx#Sheet1!B4:F20` |  |  | Not a valid part. A range uses `/`, not `!` |
   | `book.xlsx#Q1#2026/A1:B2` |  |  | A locator holds exactly one `#`. Write `#` in a sheet name as `%23` |
   | `book.xlsx#Q1%232026/A1:B2` | `book.xlsx` | `Q1%232026/A1:B2` |  |
   | `book.xlsx#Rate%/A1:B2` | `book.xlsx` | `Rate%25/A1:B2` |  |
   | `book.xlsx#b1` |  |  | A spreadsheet has no `bM`. Use `SHEET/CELL:CELL` |
   | `rows.csv#b200` | `rows.csv` | `b200` |  |
   | `book.xlsx#p1/A1:B2` | `book.xlsx` | `p1/A1:B2` |  |
   | `book.xlsx#p1/b2:b9` |  |  | Column letters are upper case |
   | `book.xlsx#p1/b2` |  |  | XLSX has no fixed pages. `p1/b2` is a page and a block, not a cell |
   | `book.xlsx#Sales Q1 2026/A1:Z99` | `book.xlsx` | `Sales Q1 2026/A1:Z99` |  |
   | `book.xlsx#Sheet1/B2:A1` |  |  | The first cell is the top-left cell |
   | `book.xlsx#Sheet1/A0:B2` |  |  | Row numbers count from 1 |
   | `book.xlsx#Sheet1/$A$1:$B$2` |  |  | A cell has no `$` |
   | `book.xlsx#Sheet1/A:C` |  |  | A cell has a column and a row |
   | `book.xlsx#Sheet1/XFE1:XFE2` |  |  | The last column is `XFD` |
   | `book.xlsx#/A1:B2` |  |  | A sheet name has at least one character |
   | `notes.md#Sheet1/A1:B2` |  |  | A cell range is valid only on a spreadsheet |

## Reasons

- One grammar lets the output of one command be the input of the next command.
- A grammar in ABNF gives each string one result, and a parser test can read the vectors.
- One `#` and one escape give each locator one split. A rule that searches for the last valid part gives two readings when a name holds `#`.
- An error for an invalid part tells the user about a typing mistake. A file name with `#` is rare, and the escape covers it.
- A command never decodes a plain path, so each file name works as it does in each other program. Only a locator has escapes.
- A literal `%` keeps a name such as `rate% list.pdf` easy to type in a locator. Only `%23` and `%25` change a name.
- A control character is not visible in a terminal or a log, so two different locators can look the same. A plain path keeps each name that the file system permits.
- A spreadsheet has cells, not blocks. One form for each format family gives each string one result.
- The parameters of RFC 8118, for example `nameddest`, can hold percent-encoded text.
- A page label can repeat or be absent, so it cannot be an address. PDF tools and RFC 8118 count page positions from 1.
- The pages of a DOCX file depend on the installed fonts. The same `notes.docx#p3` would name different text on two machines.
- `bM` gives each block of a document with no fixed pages an address. A heading number can be absent or repeat, so it cannot be the only form.
- A browser and a user copy PDF links in the form `#page=N`. One printed form keeps the output the same for each input form. A viewer adds `zoom` and other parameters, so Weavon ignores them.
- A clause number such as "4.2" also occurs in body text, for example "see 4.2". A text search finds those places too. `h4.2` finds only the heading or the clause.
- A comparison by integer parts tells 2.10 from 2.1.
- A locator that picks one of two matches with no warning reads the wrong clause. A list of the candidates lets the user choose.
- Upper-case cell letters keep a cell apart from a block. `p1/B2` is a cell, and `p1/b2` is a block.
- bash and zsh expand `!` in a command line (history expansion), also inside double quotes. `#` breaks only with an option that the user turns on, and quotes stop it.
- A page number that changes with `--pages` would point at a different page in the original file. The original number stays true.
- The required `address` field lets a program go from each chunk back to its place in the source.
- `--tokens` names the unit of the limit. `--budget` does not say which unit it counts. The alias keeps current scripts working.

## Rejected options

- **A different grammar for each command.** A locator from one command would not work in a different command.
- **`PATH` up to the last `#` that a valid part follows.** A sheet name or a directory name with `#` would have two readings, and a mistyped part would become a file name.
- **Decoding of `%23` and `%25` in a plain path.** A file with `%23` in its name would need a different spelling with and without a part.
- **An error for a `%` that starts no escape.** `rate% list.pdf#p1` would be an error, although it has one reading.
- **`bM` on a spreadsheet.** Two locators would name one place, and a block of a sheet has no clear order.
- **A backslash escape.** The shell also reads a backslash, so a user would type two of them.
- **The printed page label as `N`.** Two pages can have the same label.
- **`pN` on a DOCX file now.** The pages change with the installed fonts.
- **`hNUMBER` as the address of a chunk.** Some chunks have no heading number, and two headings can have the same number.
- **A text search for a clause number.** It also finds the number in body text.
- **The first match of an ambiguous `hNUMBER`.** The user would read the wrong clause with no warning.
- **`!` between sheet and cells, as spreadsheet programs write it.** The shell expands it.
- **A reversed range that Weavon puts in order.** Two strings would name one range, and the printed form would differ from the input.
- **A different character than `#` because of `EXTENDED_GLOB`.** The option is off by default, and quotes solve it.
- **Page numbers that start again at 1 after `--pages`.** They do not name the page in the original file.
- **`--budget` as the name of the size limit.** The name does not give the unit.
- **`address` as an optional field.** A chunk with no address cannot go back to its source.
- **A required `page` field on each format.** A Markdown or DOCX chunk has no page.

## Later records

- A later record can add `pN` for a DOCX file that holds the page breaks that Word recorded (`w:lastRenderedPageBreak`).
- A later record decides a short form for one cell and for a whole sheet. It must not change the result of a row in the test vectors. For example, `SHEET/CELL` for one cell and `SHEET/` for a whole sheet fit the grammar. A cell starts with an upper-case letter, a block starts with `b`, and no form of this record ends with `/`.
- Since 2026-12-21, the parser reads `SHEET/CELL` as the range `SHEET/CELL:CELL` of one cell and prints the range form. For example, `book.xlsx#Sheet1/C2` prints as `book.xlsx#Sheet1/C2:C2`. No row of the test vectors changes. `SHEET/` for a whole sheet is still open.
