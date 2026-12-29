# 0001. Commands

Status. Accepted. Recorded on 2026-12-09, accepted on 2026-12-10, amended on 2026-12-29. It binds the command names that users type. For the commands in your build, run `weavon help all`.

## Context

A reader who knows a task may not know the command for it. A script may depend on
a spelling or a JSON shape that an earlier release supplied.

## Decision

### Command names and help

Amended on 2026-12-29. These rules replace the original list of 17 commands.

1. The first screen fits in 23 lines of 80 columns. The full build shows 12 examples.
   `weavon help` accepts the groups `reading`, `changing`, `checking`, `building`,
   `connecting` and `installing`. A group name is a help topic.
2. Show only operations that the build can run. The registry reserves 31 root names.
   A command has one to three words of lowercase ASCII letters. Options may contain
   hyphens. The words after `help` name a topic, as in `weavon help edit row add`.
3. `weavon help all` lists the commands and options. `weavon help agent` prints the
   bundled guide. Help, completion and manual pages use the same registry.
4. `check` does not change documents. `fix` names a separate operation.

### Compatibility

5. `weavon --help --json` keeps the original `commands` array with its usage, examples
   and options. The separate `tree` field describes enabled command paths.
6. Keep the result, files and exit status of each shipped spelling. Keep the arrays of
   `lint --json` and `preflight --json` and the output of `check --preflight`.
   `check --json` identifies its object as `weavon.check` with `schema_version` set to `1.0`.
7. `find`, `init`, `completions`, `trust` and `fmt` stay silent. Keep `git-setup --merge`
   permanently because Git configuration files use it. `fmt` still writes to standard
   output for hooks. With `--json`, the formatter returns a single `weavon.edit.format`
   object for all inputs. PDF edits and diffs written to a file return a JSON receipt
   with `--json`. A rename notice requires interactive input and output, no CI
   and no JSON. `weavon help old` lists the spellings.
8. Keep every shipped spelling until at least 1.0. Removing one requires a separate
   decision record.
9. Choose a child only if enough operands follow it after option values. For example,
   `check truth` checks a file named `truth`. Neither `build` nor `index` takes child
   commands. A directory such as `vault` remains an operand.
10. Commands take precedence over files except for `version`, `licenses`, `licences`
    and `selftest`. If a command has a usage error and a matching file exists,
    return 6 and print `Fix: weavon ./NAME`. Never run a suggested command.

### Options

11. `fill FILE DATA` fills a form or template. `merge` handles multiple rows.
12. Pandoc owns `-F` and `-i`. Native names cannot take a Pandoc option or an
    unambiguous abbreviation. A command word and a dashed option have different
    positions in the grammar.
13. Examples of document edits write a copy. Use `edit cell FILE SHEET/CELL VALUE`
    for one spreadsheet cell and `edit text FILE OLD NEW` to replace text.
14. Use `--in-place` to request replacement when a command supports it.
15. Never replace standard input. A replacement must check its preconditions
    before writing the result.
16. Keep Pandoc mode independent of the native command tree.

17. `weavon check` has one option `--fail-on`. Its value is a comma list, for example `--fail-on error,dropped`. Each item of the list is a value of this table. `check` exits with 1 when one finding matches one item of the list. Otherwise it exits with 0.

   | Value | A finding that matches | On 2026-12-10 |
   | --- | --- | --- |
   | `error` | A diagnostic with the severity `error` | `check` and `lint` |
   | `warning` | A diagnostic with the severity `error` or `warning` | `check` and `lint` |
   | `dropped` | An audit event for a dropped element | `audit` |
   | `degraded` | An audit event for a dropped or degraded element | `audit` |
   | `any` | Each diagnostic and each audit event | `audit`, for each audit event |
   | `never` | No finding. `never` must be the only item of the list. | `check`, `lint` and `audit` |

   - The default of `weavon check` is `error`. The default was `warning` before, so the release notes name this change.
   - When the user gives no `--fail-on`, the alias `weavon lint` uses `--fail-on warning`, and the alias `weavon audit` uses `--fail-on dropped`. These were the defaults on 2026-12-10, so each alias keeps its exit code.
   - A value that is not in the table, an empty item and a list with `never` and a different item are errors.

18. `weavon check --preflight FILE` checks the visible page area after cropping and rotation. For other input formats, Weavon first makes a PDF with its embedded engine. Preflight reports overlapping items, clipping, text below 5 points, blank pages, missing resources and unsupported layout. A warning can describe an intentional choice, such as a blank page.

   - The check divides the overlap area by the area of the smaller box. A warning requires a ratio above 0.15. The check allows for text spacing, backgrounds and boxes inside other boxes.
   - The preview uses the PDF glyph positions and the built-in Arimo font. If the preview cannot decode an image, the report identifies the image area.
   - `--overlay DIR` writes `page-1.png`, `page-2.png` and one JSON file for each image. With `--overlay out.png`, the names are `out.png`, `out-2.png` and so on. Red boxes mark defects. Grey boxes mark unsupported layout. The label identifies the source or the page item. `check` does not replace a file that exists, as `--evidence` does not.
   - `weavon FILE -o out.png --contact-sheet` tiles the pages in reading order. Add `--overlay` to mark findings and write `out.png.json`.
   - `--json` and the image reports use the same array of findings. The page number starts at 1. Each box gives `[x, y, width, height]`. The origin of `bbox_pt` is the PDF origin with y up. The origin of `bbox_px` is the top left of the image with y down. The preview uses 144 dots per inch. On a contact sheet the pixel coordinates include the tile offset.

## Reasons

Examples fit in a terminal. A group gives readers a short list for one kind of work.
Keeping the old machine interface lets scripts and Git hooks work across upgrades.

## Rejected options

One line per command leaves little room for examples. Removing aliases in the same
release would force users to update scripts before they could upgrade.

## Later records

A later record decides how `--in-place` handles a symbolic link, the file mode of the input, and a crash between the write and the rename.
