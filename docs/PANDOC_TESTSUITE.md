# The Pandoc test suite

`tools/pandoc-testsuite/run.py` runs the Pandoc test suite against a
program that has the Pandoc command line. The program can be the oracle or
Weavon.

## Licence boundary

Pandoc and its tests are GPL. The tool reads the test files from a Pandoc
source tree when it runs. The repository holds no Pandoc test file, no test
input, no expected output and no table that copies them. The results name
each test by its identifier only. The identifier is the group and the first
16 hexadecimal digits of the SHA-256 of the test title, for example
`old/69eb4a2573833a86`. The tool computes the title from the local tree when
it runs. `--filter TEXT` selects each test whose identifier or title contains
`TEXT`.

## Usage

Run each command from the root of the worktree.

```sh
# All supported tests against Weavon.
cargo build -p weavon-cli
python3 tools/pandoc-testsuite/run.py --pandoc target/debug/weavon \
  --oracle "$WEAVON_ORACLE_PANDOC" \
  --suite "$WEAVON_PANDOC_SRC/test" --out "$TMPDIR/weavon.json"

# A part of the suite, with the difference for each failure.
python3 tools/pandoc-testsuite/run.py --pandoc target/debug/weavon \
  --suite "$WEAVON_PANDOC_SRC/test" --filter command/emoji --show-failures

# Fail when a test of the baseline does not pass.
python3 tools/pandoc-testsuite/run.py --pandoc target/debug/weavon \
  --suite "$WEAVON_PANDOC_SRC/test" --baseline spec/pandoc-testsuite-baseline.json

# The unit tests of the tool.
python3 -B -m unittest discover -s tools/pandoc-testsuite
```

Other options:

- `--oracle PROGRAM` names the reference Pandoc that reads the expected files
  of the DOCX, ODT, PPTX and XLSX reader tests. The default is
  `$WEAVON_ORACLE_PANDOC`. Without a reference program, the tool does not run
  these groups, prints one line with the reason, and reports them as "not
  checked". A `--baseline` check then names each of these tests with the
  same reason.
- `--label NAME` stores the results under the key `NAME` of the `--out` file
  and keeps the other keys. `spec/pandoc-testsuite.json` holds one run of
  Weavon without a label.
- `--write-baseline FILE` writes the identifiers of the passing tests.
- `--timeout SECONDS` sets the time limit for one test (default 60).
- `--jobs N` sets the number of threads (default 4).
- `--tables` prints the tables of this document.

The tool exits with 1 when a test of the baseline does not pass, and with 0
in all other cases.

The unit tests include one test that needs `$WEAVON_ORACLE_PANDOC` and
`$WEAVON_PANDOC_SRC`. Set both variables first, or the test is skipped.

## How the tool runs a test

The tool makes a temporary directory with a link `pandoc` to the program. It
runs each test in the `test/` directory of the source tree, as the Pandoc test
driver does. Each run starts in a new process session. At the time limit, the
tool stops the whole process group and waits at most 5 seconds for the pipes.
A process that starts its own session leaves the group. The tool cannot stop
such a process, and it can continue to run after the time limit.
The environment is fixed:

| Variable | Value | Source |
|---|---|---|
| `PATH` | the link directory, then `/usr/bin:/bin:/usr/sbin:/sbin` | `Tests/Helpers.hs` puts the test program first |
| `TMP` | `.` | `Tests/Helpers.hs` |
| `HOME` | `./` | `Tests/Helpers.hs` |
| `LANG`, `LC_ALL` | `en_US.UTF-8` | the conformance harness |
| `TZ` | `UTC` | the conformance harness |

`Tests/Helpers.hs` adds the full `PATH` of the caller after the directory of
the test program. The tool uses a fixed `PATH` instead, so that the result
does not depend on the settings of the user. Each command test calls only
`pandoc` and `| pandoc`, so the fixed `PATH` does not change a result.

`SOURCE_DATE_EPOCH` is not set. With this variable, Pandoc adds a PDF trailer
ID to LaTeX output, and 10 command and golden tests then fail with the oracle.

The tool has three kinds of test:

1. **Command tests** (group `command`). Each fenced code block of
   `test/command/*.md` is one test. The title is `command/FILE#N`, where
   `N` counts the code blocks of the file from 1. The tool splits the block as
   `Tests/Command.hs` does: the `%` line (with `\` continuation lines) is a
   shell command, the lines up to `^D` are the input, and the lines after
   `^D` up to a `.` line are the expected text. `/bin/sh` runs the command.
   The actual text is each line of standard error with the prefix `2> `, then
   standard output, then `=> CODE` when the exit code is not 0.
   The tool finds the code blocks like the Pandoc Markdown reader: it skips
   HTML comments and keeps tabs. A check found the same blocks as the oracle
   (`pandoc --preserve-tabs -t json`) in all 1127 files.
2. **Golden file tests** (group `old`). The tool reads the `tests` list of
   `Tests/Old.hs` with a small evaluator for the Haskell expressions in it
   (`testGroup`, lists, `$`, `++`, `<.>`, `</>`, `map` with a lambda,
   `mconcat`) and the helper functions of that file (`test'`,
   `writerTests'`, `extWriterTests'`, `lhsWriterTests'`, `lhsReaderTest'`,
   `s5WriterTest'`, `fb2WriterTest'`). The title of a test is the path of
   group names and the test name. A repeated name gets `#2`, `#3` and so on.
   The program must exit with 0, and its standard output, without carriage
   returns, must be equal to the expected file. The FB2 tests use the
   normalization of `fb2WriterTest` (`formatXML`, then a filter that also
   removes empty lines).
3. **Reader tests for file formats** (groups `readers/...`). The tool reads
   the `testCompare` entries of `Tests/Readers/Docx.hs`, `Pptx.hs` and
   `Xlsx.hs`, the name lists of `Tests/Readers/ODT.hs`, the `fb2Test` entries
   of `FB2.hs` and the `rtfTest` list of `RTF.hs`. The Haskell tests compare
   documents, not text. So for DOCX, PPTX, XLSX and ODT the program under
   test converts the input file to Pandoc JSON, and the oracle (`--oracle`)
   converts the expected file. The tool compares the two JSON values. The
   comparison keeps Booleans, integers, floats and strings apart, and each
   element of `pandoc-api-version` must be an integer. If the
   `--list-extensions` call of the oracle fails, the test fails. The
   program under test never reads the expected file, so a program with a
   constant output fails these tests. A `def{readerExtensions = ...}` record
   sets the exact set of extensions: the tool asks the oracle for the
   defaults with `--list-extensions` and turns the others off. `readerTrackChanges`
   becomes `--track-changes`, and `readerStandalone=True` becomes
   `--standalone`. The FB2 and RTF tests compare the text of
   `pandoc -t native -s` with the expected file.

## Results

The numbers come from [`spec/pandoc-testsuite.json`](../spec/pandoc-testsuite.json),
with the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> oracle (arm64) and the source tree in `$WEAVON_PANDOC_SRC`.
The oracle passes each test of that tree that runs as a command.

The Pandoc test tree has <!-- fact:pandoc_testsuite_units -->4,417<!-- /fact --> tests. <!-- fact:pandoc_testsuite_not_applicable -->1,998<!-- /fact --> of them are Haskell unit
tests inside Pandoc. They are not applicable to a black-box run, and the
numbers in this section do not count them. The tool counts them from the
Haskell test modules, so this number is an estimate (see the second table
below). The other <!-- fact:pandoc_testsuite_total -->2,419<!-- /fact --> tests run as commands.

Most of these Haskell tests give their input or their expected result as
Haskell values, or call functions of the Pandoc library. The 139 archive
writer tests (`hs/Writers/Docx`, `hs/Writers/Powerpoint` and `hs/Writers/ODT`)
also write a file, but the test tree gives their input files, their writer
options and the parts of the archive that they compare only as Haskell code,
with no command line. A black-box runner cannot get a command from them
without a translation of that Haskell code, and the project rules forbid that
translation. The conformance harness compares the DOCX, PPTX and ODT writers
with the oracle instead.

| Program | Run | Pass | Fail | Not applicable to a black-box run |
| --- | ---: | ---: | ---: | ---: |
| Oracle | 2,419 | 2,419 | 0 | 1,998 |
| Weavon | 2,419 | 2,382 | 37 | 1,998 |

These tests fail in Weavon:

| Test | Cause |
| --- | --- |
| `command/4321d7b6b73130a9`, `command/19156be4be225979`, `command/4dbf9efcffd49b53` | Pandoc's completion scripts are GPL text that Weavon does not copy. |
| `command/0e9af7ed364628e9`, `command/2f5ce99aaa9288ba`, `command/340feb4ee98e6bb3`, `command/391e5c64caba010c`, `command/3ff9e5bf94f8668d`, `command/442c2712b1f28ba7`, `command/602cbea184131374`, `command/695e357b7cb84555`, `command/69e0a706f752bfb4`, `command/73833f3ff0004ef0`, `command/79f1c9e2cd5c816c`, `command/829ad88c49517279`, `command/85bf02a1d467379d`, `command/8794e9938408ef8c`, `command/8d502d53cc13d329`, `command/926a07e7c9ec38f2`, `command/96d0a4e54ea03408`, `command/a093427f4d00741b`, `command/a5d874820768f117`, `command/b6f345a824f622c8`, `command/bd0e067f7b65c519`, `command/c4cb569ecee31aca`, `command/c720013fdc0663ee`, `command/cd39b301b64cd142`, `command/ce27367273a42dde`, `command/dc17e83367e8c3f9`, `command/e92653711666ed8f`, `command/f3305dc6215e45c5`, `command/f4cee681e62e6030`, `command/f75b7d9488266155`, `command/fa8440097da5bf55`, `command/fe73255b28d29839`, `command/ffb08c5f4a0e239f` | The LaTeX reader gives a different document. See `I-LTXR-81` in [ISSUES.md](ISSUES.md). |
| `command/de527452b88afc1f` | The Markdown reader gives a different document for raw TeX. See `I-LTXR-81`. |

`spec/pandoc-testsuite.json` records the totals and the identifiers of the
passing, failing and excluded tests. `spec/pandoc-testsuite-baseline.json`
holds the passing identifiers that a run must keep.

### Supported tests and unsupported groups

The group `hs/Data` is new in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Its tests are not studied, so it is
not known if a black-box run can do a part of them.

| Group | Tests | Run | Pass | Excluded |
|---|---:|---:|---:|---:|
| `command` | 2048 | 2048 | 2011 | 0 |
| `old` | 174 | 174 | 174 | 0 |
| `readers/docx` | 108 | 108 | 108 | 0 |
| `readers/fb2` | 6 | 6 | 6 | 0 |
| `readers/odt` | 45 | 45 | 45 | 0 |
| `readers/pptx` | 12 | 12 | 12 | 0 |
| `readers/rtf` | 17 | 17 | 17 | 0 |
| `readers/xlsx` | 9 | 9 | 9 | 0 |

| Group | Tests | Reason |
|---|---:|---|
| `hs/Data` | 18 | not studied |
| `hs/ImageSize` | 62 | the tests call internal Haskell functions |
| `hs/MediaBag` | 5 | the tests call internal Haskell functions |
| `hs/Readers/Creole` | 51 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/DokuWiki` | 75 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/EPUB` | 6 | the tests inspect the media bag of the reader, which the command line does not show |
| `hs/Readers/HTML` | 30 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/JATS` | 14 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Jira` | 37 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/LaTeX` | 91 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Man` | 66 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Markdown` | 112 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Mdoc` | 103 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Muse` | 240 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Block` | 25 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Block/CodeBlock` | 16 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Block/Figure` | 7 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Block/Header` | 27 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Block/List` | 34 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Block/Table` | 17 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Directive` | 42 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Inline` | 75 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Inline/Citation` | 12 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Inline/Note` | 7 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Inline/Smart` | 8 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Org/Meta` | 38 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Pod` | 37 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/RST` | 40 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Readers/Txt2Tags` | 58 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Shared` | 15 | the tests call internal Haskell functions |
| `hs/Writers/AnnotatedTable` | 7 | QuickCheck properties of an internal Haskell module |
| `hs/Writers/AsciiDoc` | 12 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/BBCode` | 76 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/ConTeXt` | 8 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/DocBook` | 26 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Docx` | 48 | the tests compare the XML parts of the output archive with a Haskell normalization |
| `hs/Writers/FB2` | 3 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/HTML` | 17 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/JATS` | 21 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Jira` | 22 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/LaTeX` | 30 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Markdown` | 26 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Markua` | 4 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Ms` | 2 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Muse` | 155 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Native` | 2 | QuickCheck properties on random Haskell values |
| `hs/Writers/ODT` | 1 | the test calls the FODT writer in Haskell and checks the image references in the XML output |
| `hs/Writers/Org` | 8 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Plain` | 1 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Powerpoint` | 92 | the tests compare the XML parts of the output archive with a Haskell normalization |
| `hs/Writers/RST` | 21 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/TEI` | 5 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/Writers/Txt2Tags` | 34 | the tests give Haskell values (Pandoc builders) that only Haskell can evaluate |
| `hs/XML` | 1 | the tests call internal Haskell functions |
| `readers/docx` | 8 | media bag and warning-list tests inspect reader state that the command line does not show |

The second table gives an estimate for each group that the tool cannot run.
For a Haskell module, the tool removes the comments and counts each `=?>`
pair and each line with a call of a test constructor (`testCase`,
`testProperty`, `goldenTest`, `docxTest` and others). A call with a variable
as the name is in a helper body and does not count. `pptxTests` makes two
tests. The row `readers/docx` counts the 4 media bag tests and the 4 warning
tests of `Tests/Readers/Docx.hs`, which the tool runs in part.

### Tests that compare with the oracle

`tools/pandoc-testsuite/exclusions.json` can list tests where the test tree
differs from the oracle, each with a reason. The list has
<!-- fact:pandoc_testsuite_excluded -->0<!-- /fact --> tests, because the oracle,
<!-- fact:pandoc_testsuite_oracle -->Pandoc 3.15<!-- /fact -->, passes each test of the tree.
With `--oracle`, the tool runs a test of the list against the output of the
oracle for the same command, not against the expected text of the tree. A
command test compares the text, a golden test compares the standard output,
and a reader test compares the JSON of both programs for the same input.
Without `--oracle`, the run counts such a test as skipped.

## Limits

- The Haskell reader and writer tests (`Tests/Readers/*.hs`,
  `Tests/Writers/*.hs`) give the input or the expected result as Pandoc
  builder expressions, for example `para (emph "x")`. Only Haskell can
  evaluate them. No test of these modules is a plain pair of texts.
- The archive writer tests (DOCX, ODT, PPTX) compare the XML parts of the
  output with a normalization in Haskell. The tool does not run them.
- The command tests run in the source tree. None of them writes a file
  there. After a full run, no file in the tree had changed.
