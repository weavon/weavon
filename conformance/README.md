# Conformance suite

The conformance suite compares Weavon with Pandoc 3.14 (the oracle).

## Case files

A case file is a TOML file in `conformance/cases/SUITE/NAME.toml`. One file
holds many cases. Keep related cases in one file.

```toml
# Defaults for each case in the file.
from = "markdown"          # the input format, with optional extension changes
to = ["html", "native"]    # the output formats
args = ["--wrap=none"]     # more options for each command

[[case]]
id = "emphasis"
input = '''
*text*
'''
```

Fields of a case:

| Field | Meaning |
| --- | --- |
| `id` | The case name. It is unique in the file and has no `#`. |
| `input` | The standard input, as text. |
| `input_file` | A file in `conformance/fixtures/` that is the standard input. Use it for binary input. |
| `from`, `to`, `args` | Replace the defaults of the file. |
| `cmd` | A full argument list. The case then has one unit and uses no `from` or `to`. |
| `files` | More files for the working directory: a table from file name to text. |
| `env` | More environment variables: a table from name to value, for example `{ XDG_DATA_HOME = "xdg" }`. |
| `unset_env` | Variables of the fixed environment that the programs of the case do not get: `SOURCE_DATE_EPOCH`, `TZ`, `LANG` or `LC_ALL`, for example `["SOURCE_DATE_EPOCH"]`. |
| `capture_files` | Capture work-folder changes. Use `{}` for byte comparison or `{ zip = ["result.docx"] }` to compare the entries of named ZIP outputs. A file can set this field as a default for its cases. |
| `covers` | More capability tags, for example `["ext:smart", "opt:toc"]`. |
| `reader_error` | `true` when the reader rejects the input. The case then has no write units, because the oracle gives no document tree. A file can set this field as a default for its cases. |
| `oracle_data` | Data files that Pandoc has built in and Weavon does not ship, for example `["reference.docx"]`. `run` and `show` get each file from the declared oracle (`pandoc --print-default-data-file NAME`) into a temporary folder and give that folder to Weavon with `--data-dir`. The read unit of the case gets no data file, because the document tree uses none. The stored result of each other unit keeps only a digest of its stdout (see [Digests](#digests)). Without the oracle, such a unit is skipped and the run fails. The conformance test checks that exactly these units are skipped, because `cargo test` runs without Pandoc. With the oracle, a unit that passes without its data files fails, so a case names only the data files that it needs. |

## Units

The harness makes these units from a case with `from` and `to`:

| Unit | Command | Passes when |
| --- | --- | --- |
| `CASE#read` | `pandoc -f FROM -t json` | The document tree is equal to the tree from the oracle, with the same order of the metadata keys. |
| `CASE#write:TO` | `pandoc -f json -t TO`, with the tree from the oracle as input | The output is equal. |
| `CASE#e2e:TO` | `pandoc -f FROM -t TO` | The output is equal. |

A case with `cmd` gives one unit, `CASE#cmd`.

The read unit tests a reader without a writer. The write unit tests a writer
without a reader. A unit also needs the same exit code and the same standard
error output as the oracle.

Each unit must run. A write unit cannot run when the oracle rejects the input
of its case. `run` then reports the unit as skipped, with the cause, and the
baseline check and the conformance test fail. Give such a case
`reader_error = true`. When the oracle reads the input of a case with
`reader_error`, the read unit fails, so a wrong mark cannot remove write units.

Text output must have the same bytes. A ZIP format (DOCX, ODT, EPUB, PPTX,
chunked HTML) must have the same entries with the same content. The harness
ignores the order, the time stamps and the compression of the entries, with
one exception: when the oracle archive starts with a `mimetype` entry without
compression, as an EPUB or ODT container must, the Weavon archive must start
with the same entry without compression. The report counts byte-identical and
content-identical results separately.

A `cmd` unit has no output format. When the oracle stdout of a `cmd` unit
starts with `PK\x03\x04`, the harness compares the two outputs as ZIP
archives. The entry names and contents must be equal, and the first entry must
have the same name. When the oracle stores the first entry without
compression, Weavon must do the same. The harness ignores the time stamps,
the compression method and level of each other entry, and the central
directory layout. If one of the two outputs is not a valid archive, the bytes
must be equal. A failure names each missing, extra, or different entry.

The full identifier of a unit is `SUITE/NAME/CASE#UNIT`.

### Digests

A unit with `oracle_data` writes parts of the data files of Pandoc to its
stdout. The licence of these files does not permit them in the repository,
so the stored result keeps only a digest of stdout. The digest is the SHA-256
and the length in bytes. When stdout is a ZIP archive, the digest also keeps the
SHA-256 of each entry, the name of the first entry, and whether the first
entry has no compression. The harness compares the same digest of the Weavon
stdout. A text output must have the same bytes, with no change of line ends.
A ZIP output must have the same entries, by the rules above. `record` writes
a digest for each such unit, and a stored result in the other form is not
current, so `record` writes it again. `show` runs the oracle again to print
the expected stdout.

For a case with `capture_files`, the harness starts each run in a separate
folder. It compares the files and directories that the run adds, changes,
or removes. This includes `.home`. The stored result uses SHA-256 for file
contents. The harness records a symbolic link as a link and hashes its target
name. When the oracle writes a ZIP with `mimetype` as its first entry and
leaves that entry uncompressed, Weavon must do the same.

## Commands

Run these from the repository root. `record` and `verify-oracle` need the
oracle: set `WEAVON_ORACLE_PANDOC` to the path of the Pandoc binary that
`spec/inventory/oracle.json` declares.

```sh
# Run the oracle for each new unit and store the results in conformance/expected/.
cargo run -q -p weavon-harness -- record

# Compare Weavon with the stored results. Fail when a unit of the baseline does not pass.
cargo build -p weavon-cli
cargo run -q -p weavon-harness -- run --baseline spec/baseline.json

# Show one unit: the command, the input, the expected result and the Weavon result.
cargo run -q -p weavon-harness -- show 'json/roundtrip/numbers#write:json'

# Run only the units whose identifier contains a text.
cargo run -q -p weavon-harness -- run --filter markdown/

# Run only the units that capture work-folder changes.
cargo run -q -p weavon-harness -- run --files
```

The `files` measurement suite also checks media extraction from DOCX, ODT,
EPUB and PPTX. It uses the oracle to make those inputs from
`conformance/fixtures/files/media-sample.md` and saves them in the evidence
folder for the run. Use `python3 tools/measure/measure.py --suite files --filter
files/media/` to run those cases and inspect their reports.

## Rules

- The stored results in `conformance/expected/` come from the oracle only.
  Do not edit them by hand. If a result from the oracle looks wrong, record it
  in `docs/ISSUES.md`.
- `spec/baseline.json` lists the units that pass on `main`. A change must not
  make one of them fail. After a merge, a maintainer updates the baseline with
  `scripts/gate.sh --update-spec`.
- The harness runs each program with a fixed environment and a fixed clock
  (`SOURCE_DATE_EPOCH=1700000000`), under the program name `pandoc`. A case
  can remove a variable with `unset_env`.
- A stored result belongs to one command line, one standard input, one set
  of files, one set of environment variables and the contents of each `conformance/fixtures/` file that the
  arguments name. When you change a case or one of its fixtures, its stored
  results are out of date. `run` reports such a unit as "not recorded", which
  is a failure. Run `record` again.
- A run that the harness stops (time limit) or cannot start is never a result.
  `record` refuses it, and `run` reports the unit as "no result".
- `record` runs the oracle two times for each unit, in two folders, and
  stores the result only when both runs agree. Pandoc makes the identifier of
  an EPUB book and the `id` of a notebook cell at random. If the runs differ
  only in these values, the stored result has the field `random_fixed`, and
  `run` compares such a unit with a fixed text in place of these values. If
  the runs differ in another way, `record` reports an oracle error and exits
  with 1.
- `run` prints the number of units, and how many pass, fail and are
  skipped. The three numbers add up to the number of units.
- `record`, `run` and `verify-oracle` print the number of skipped write units
  as `writer_skipped`. `run` and `verify-oracle` exit with 1 when it is
  above `--allow-writer-skips N`. The default of `N` is 0.
- `run` without `--baseline` exits with 0 also when units fail. Use
  `--baseline spec/baseline.json` to get a failure exit code for a regression
  or for a skipped unit.
- `spec/inventory/oracle.json` declares the oracle: the first line of its
  `--version` output and the SHA-256 of its binary. `record` and
  `verify-oracle` refuse a binary with a different version or SHA-256, and
  refuse a Weavon binary. To move to a new Pandoc release on purpose, run
  `record --register-oracle` with the new binary.
- Each expected file names the oracle version that recorded it. `run`,
  `show` and the conformance test fail when a loaded expected file names a
  version other than the declared one. Thus a move to a new Pandoc release
  cannot pass with the results of the old release.
- A stored result is current when its input fingerprint is the same, its
  file names the version of the oracle, and it keeps stdout in the form of
  the unit (a digest for a unit with `oracle_data`, see [Digests](#digests)).
  `record` without a filter runs the
  oracle for each unit that has no current result, removes results that
  have no unit, and sets the version of each file whose units it all
  recorded without error. After a version move, that is each unit of the
  suite. `record --filter TEXT` does the same only for the selected units.
  It removes no result, and it sets the version of a file only when it
  recorded each stored unit of that file. `--all` runs the oracle for each
  selected unit, also when its result is current.
- `record` and `verify-oracle` start at most 2 oracle processes at the same
  time, because of the memory of the machine. `record` runs the oracle only
  for a unit with no current stored result, and writes only the expected
  files that change.
- `verify-oracle` keeps the digest of each stored result that the oracle
  confirmed in `target/harness/verified-oracle.json`. It runs the oracle again
  only for a unit whose digest changed: a different oracle version, input or
  stored result. `verify-oracle --all` runs the oracle for each unit.
- Each command of the harness uses one scratch folder for each worker thread
  under `$TMPDIR` and removes the scratch folder at its end, also after an
  error or a signal.
