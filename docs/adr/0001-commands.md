# 0001. Commands

Status. Accepted. Recorded on 2026-12-09, accepted on 2026-12-10. This record defines the target command set. For the commands in your build, run `weavon help --all`.

## Context

At the time of this decision, the help screen listed each command on its own line. Some words name parts of one job. For example, `chunk` is a part of extraction, and `lint` and `audit` both check a document. A new user must read many lines to find the command for a job.

## Decision

### Commands

1. The proposed help screen has one line for each of these 17 commands, in this order. The middle column tells what `origin/main` did on 2026-12-10, when the owner accepted this record. It is history. A command marked "Name of the plan" did not exist on that date. [`NATIVE_FEATURES.md`](../NATIVE_FEATURES.md) tells what each command does now.

   | Command | On `origin/main` on 2026-12-10 | Target |
   | --- | --- | --- |
   | convert, written `weavon IN -o OUT` with no command word, or `weavon convert IN -o OUT` | Both forms work. `weavon help convert` prints the help of `convert`. | Also repeated conversion after each change, as `--watch` |
   | `inspect` | Exists. It shows the format, the extensions and the tree of a document. | Also the citation graph, as `inspect DIR --citations` |
   | `grep` | Name of the plan | Search in a document, with a locator for each result |
   | `read` | Name of the plan | Read the part of a document that a locator names |
   | `extract` | Exists. It extracts documents and URLs to Markdown, JSON or chunks. | Also the chunks of `chunk` |
   | `index` | Name of the plan | A search index of documents |
   | `edit` | Name of the plan | Change a document. Signing, as `edit --sign`. Formatting, as `edit --fmt` |
   | `fill` | Name of the plan. `weavon merge` filled a template from a data file and needed `--output-dir DIR`, also for one row. | Data in a template: a document template or a PDF form. One row gives one output with `-o`. Many rows need `--output-dir` |
   | `redact` | Exists | No change of the command |
   | `pdf` | Name of the plan | Page operations on a PDF file |
   | `check` | Exists. Font, glyph and PDF compliance checks, with `--fail-on error`, `warning` or `never`. The default is `warning`. | Also lint, audit, citations, evidence bundles and the PDF preflight, with one `--fail-on` (rule 17) |
   | `diff` | Exists. A semantic diff of two documents | Also a matrix of many documents, as `diff --matrix` |
   | `build` | Exists. A parallel batch conversion. Many inputs give many outputs, and the output folder mirrors the tree of the inputs. | Also many inputs to one output, a vault as `build DIR --to vault`, and `--watch` |
   | `serve` | Name of the plan. `weavon server` ran the HTTP server, and `weavon preview` ran the live preview. | The HTTP conversion server with no file. The live preview of a file, as `serve FILE` |
   | `mcp` | Exists | No change |
   | `lsp` | Exists | No change |
   | `setup` | Exists. The drop-in `pandoc` link, with `--as-pandoc`, `--unlink` and `--fonts` | Also init, shell completions, Git setup as `setup git`, the environment check as `setup --check`, and `--tokens` |

2. The help screen shows a command only when its code exists. The list of 17 is the target. A command that does not exist yet is not on the screen.
3. `index` is the one new top-level command. Each other command on the list holds the job of one or more old commands.
4. `check` never writes a document. There is no `check --fix`. `weavon help licenses` is a help topic and not a command. On 2026-12-10, it was a name of the plan. On `origin/main` on 2026-12-10, `weavon help licenses` gave the error `unknown command 'licenses'`, and `weavon licenses` read `licenses` as the path of an input file. When no file had that name, it gave the error `cannot read licenses: no such file`.

### Old names

5. An old name works as a hidden alias of its new form. The help screen and `--help --json` show one name for each command. They do not show the old name. This table gives the new form of each old name. A name marked "Never shipped" is a name of the plan that no release had. It is an alias so that the plan and the documents can use one table.

   | Old name | On `origin/main` on 2026-12-10 | New form |
   | --- | --- | --- |
   | `weavon watch` | Exists | `weavon IN -o OUT --watch` |
   | `weavon preview FILE` | Exists | `weavon serve FILE` |
   | `weavon server` | Exists | `weavon serve` |
   | `weavon merge` | Exists | `weavon fill` |
   | `weavon fmt` | Exists | `weavon edit --fmt` |
   | `weavon chunk` | Exists | `weavon extract` |
   | `weavon lint`, `weavon audit` | Exist | `weavon check`, with the `--fail-on` default of rule 17 |
   | `weavon init`, `weavon completions` | Exist | `weavon setup` |
   | `weavon git-setup` | Exists | `weavon setup git` |
   | `weavon doctor` | Exists | `weavon setup --check` |
   | `weavon scan FILE` | Never shipped | `weavon check FILE` |
   | `weavon cite-check` | Never shipped | `weavon check --citations` |
   | `weavon preflight` | Never shipped | `weavon check --preflight` |
   | `weavon bundle-evidence out.zip` | Never shipped | `weavon check --evidence out.zip FILE`. The current command to verify an existing bundle is `weavon verify evidence out.zip`. |
   | `weavon pack`, `weavon mux` | Never shipped | `weavon build` with many inputs |
   | `weavon concat a.docx b.xlsx c.pptx d.pdf -o all.pdf` | Never shipped | `weavon build a.docx b.xlsx c.pptx d.pdf -o all.pdf` |
   | `weavon vault DIR` | Never shipped | `weavon build DIR --to vault` |
   | `weavon graph DIR` | Never shipped | `weavon inspect DIR --citations --to json`, or `--to dot` |
   | `weavon compare-matrix A B C ...` | Never shipped | `weavon diff A B C ... --matrix` |
   | `weavon render FILE --png --contact-sheet` | Never shipped | `weavon FILE -o p.png --contact-sheet` |
   | `weavon new deck talk.md` | Never shipped | `weavon talk.md -o talk.pptx --reference-doc master.pptx` |
   | `weavon licenses` | Never shipped | `weavon help licenses` |
   | `weavon patch` | Never shipped | `weavon edit` |

6. In one release, an alias and its new form give the same exit code and the same file state. They also give the same bytes on standard output and on standard error. The promise compares two commands of the same release. It does not promise the bytes of an older release. When a new form changes an output, [0003](0003-stability.md) names the change of each structured output, and the release notes name each change. For example, `weavon chunk` writes the chunk schema `"1.0"` of 0003 from the release that adds the alias.
7. Examples of `weavon fmt`:
   - `weavon fmt f.md` prints the formatted text and does not change `f.md`. The exit code is 0.
   - `weavon fmt --check f.md` prints `would reformat` and the path when the file would change. The exit code is then 1.
   - `weavon fmt -w f.md` is `weavon edit --fmt --in-place f.md`.
   - `weavon fmt` is `weavon edit --fmt` for each format. For an Office or EPUB package, it writes the canonical form of the package.
   - `weavon fmt -w` with standard input, or with `-`, refuses the input, as `--in-place` does in rule 15. On 2026-12-10, it printed the formatted text and exited with 0, so the release notes name this change.
8. The change that adds a command also adds a test for each of its aliases. The test `alias_NAME` checks that the alias gives the same bytes as its new form.
9. The design reserves `locate`, `synth` and `view` for the full help screen.
10. A file with the same name as a command needs `./` before its name. For example, `weavon ./check -o check.html` converts the file `check`, and `weavon check` runs the command.

### Options

11. `fill` puts data into one template. One data row gives one output with `-o`. Many rows need `--output-dir`.
12. `-F` stays the Pandoc option `--filter`. No command gives `-F` a different meaning. A graph of filters is the option `--filter-graph`.
13. Each example in the help and in the documents writes a copy with `-o`.
14. On 2026-12-10, `weavon fmt -w` wrote in place, and no other command had `--in-place`.
15. `--in-place` writes the result back to the input file. It writes a temporary file and renames it over the input. It refuses standard input. `--expect-sha256 HEX` guards the write. Weavon writes the file only when the SHA-256 of the input is `HEX`.
16. `-i` has these meanings. One letter must not mean "ignore case" on one command and "overwrite the file" on a different command that also searches text.

   | Where | `-i` means | On 2026-12-10 |
   | --- | --- | --- |
   | A command that writes a document and does not search text: `edit`, `fill`, and the `pdf` operations that change a file | `--in-place` | The commands did not exist |
   | `grep` and `read` | `--ignore-case` | The commands did not exist |
   | `redact` | Nothing. `redact` has no `-i`. Use `--ignore-case` or `--in-place` | `redact` has `--ignore-case` and no `-i` |
   | A conversion, with or without the word `convert` | The Pandoc option `--incremental` | Works |

   The row for `redact` changes the earlier rule for `-i`, which gave `-i` the meaning `--in-place` on `redact`. On `redact`, `--in-place` and `--ignore-case` have only the long form. The owner decided this change on 2026-12-10.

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

- One line for each job makes the first screen short. A user finds the command for a job in one read.
- A command on the screen that does not work makes the user distrust the screen.
- An alias with the same bytes and exit code keeps each script and each Git hook that uses an old name working. For example, a pre-commit hook runs `weavon fmt --check`.
- Formatting writes a document, so it belongs to `edit`, the command that writes. `check` writes a report to standard output. Only an explicit `--overlay` request writes preview files.
- `merge` fills one template with each row of a data file. That is the job of `fill`. `build` takes many inputs.
- `--watch` is a flag of the command that it repeats, as in many build tools.
- One table of old names and new forms tells a contributor where the code of each old command goes.
- A test for each alias in the same change finds an alias that drifts from its new form before a script fails.
- `locate`, `synth` and `view` are for a small group of users. `help --all` finds them, and the first screen stays short.
- A word after `weavon` can be a command or a file. `./` makes it a path, as in a shell, so the command word wins.
- `serve FILE` serves one document, and `serve` with no file serves the conversion API.
- `doctor` and `git-setup` check and change the environment, which is the job of `setup`.
- Weavon is a drop-in replacement for Pandoc. A Pandoc command line must keep its meaning, so `-F` and the `-i` of a conversion keep the Pandoc meaning.
- `-i` is `--ignore-case` in each well-known search tool, and `grep` and `read` write no file. `redact` searches text and also writes, so a short form would mean one of two things.
- One `--fail-on` with one set of values lets a user join the checks of `lint`, `audit` and `check` in one command. A comma list sets a threshold for each kind of finding.
- The default `error` of `check` fails only on a real fault. The aliases keep their defaults, so a script that uses `lint` or `audit` gets the same exit code.
- The column of 2026-12-10 kept a contributor from building on a command that did not exist yet.
- A copy keeps the original file when a result is wrong. A rename over the input never leaves a half-written file. The SHA-256 guard stops an in-place write when a different program changed the file after the user read it.

## Rejected options

- **Show the old names on the help screen.** Two words for one job make the user ask which word to use.
- **Remove the old names.** Scripts that use them would fail.
- **Show a command before its code exists.** The user would get an error from a command that the screen offers.
- **Formatting as `check --fix`, for Markdown or for the canonical form of a package.** `check` writes no document, and its standard output is a report in human, JSON or SARIF form. A formatted document on the same output would mix two things.
- **`merge` as a part of `build`.** `merge` has one template and many outputs. `build` has many inputs.
- **Give `-F` a Weavon meaning, for example a format.** A Pandoc command line with `-F` would run a different operation.
- **`-i` as `--in-place` on `redact`.** A user who types `weavon redact -i` to ignore case, as on `grep`, would overwrite the file.
- **An alias that keeps the bytes of an older release.** The chunk schema of 0003 and other output changes could then never reach the old names.
- **`-i` as `--in-place` after each command word.** `weavon grep -i` would not ignore case, and `weavon convert -i` would not be the Pandoc option.
- **Examples that write the input file.** A user who copies an example could lose the original file.
- **A separate fail option for each kind of finding, for example `--fail-on-audit`.** A user would need to learn many options for one job.
- **The default `warning` for plain `check`.** A font warning would fail a build that has no fault.
- **A `licenses` command.** It only prints text, so it is a help topic.
- **`server` as the main name.** It is a noun among verbs. It stays as an alias.

## Later records

A later record decides how `--in-place` handles a symbolic link, the file mode of the input, and a crash between the write and the rename.
