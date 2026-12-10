### Security

- A `weavon.yaml` that you did not trust never selects an external PDF
  engine. Its `to` value does not apply to a PDF output, also with
  `--profile`, and the warning says that `to` needs trust.
- A symbolic link named `weavon.yaml` has its own trust record, and never
  gets the trust of the file that it points to.
- Weavon checks the hash of a trusted JSON filter and `pdf-engine` program
  again directly before each start of the program.
- On Unix, the trust record folder has mode 0700 and each record has mode
  0600, also with umask 0000. Weavon ignores a record that another user owns
  or that other users can write, and warns one time.
- `weavon trust` records Lua files only when the file names a Lua script, and
  does not follow a symbolic link to a folder.
- In a trusted project, the check of `require`, `dofile`, `loadfile`, and
  `package.loadlib` also applies to a file name that is a number and to a
  symbolic link.
- With `x_include`, the reader of an included document, such as a
  reStructuredText file, reads only files in the include root. This applies
  to each command that expands includes, for example `weavon build`.
- A `weavon.yaml` that you did not trust keeps the include root of
  `x_include` at the folder of the document, as in a run without the file. A
  trusted file, or a file that `--config` names, sets the root to its folder.
- Weavon stops with exit code 6 when a key, a value, or a tag in
  `weavon.yaml` has a control character, other than a tab or a line feed in
  a value. The message gives the line and the code point.

### Fixed

- `weavon trust --list` marks a record `(changed)` when the file, a script,
  or a Lua file changed.
- Each path in `weavon.yaml` starts at the folder of the file, so
  `weavon trust` in a parent folder and a run in a subfolder find the same
  scripts.
- A filter with `type: json` in `weavon.yaml` runs as a JSON filter.
- The top-level `template` of a trusted `weavon.yaml` applies to a
  conversion.
- The top-level `css` of a trusted `weavon.yaml` applies to a conversion,
  as a path from the working folder and before each `--css` value. Inline
  CSS in `css` applies only to `weavon build`.
- `weavon trust FILE` and `--config FILE` stop with exit code 6 when the file
  is not a regular file. The search for a project file skips such a file
  with one warning, also when a symbolic link named `weavon.yaml` points to
  it.
- On Unix, a backslash in a folder name is a part of the name for the search
  for `weavon.yaml`, for its trust record, and for each path in the file.
- `weavon build` names `weavon trust` once when it stops after a change.
- A trusted `weavon.yaml` runs a filter or a `pdf-engine` that it names
  without a folder, such as `pandoc-crossref`, from the `PATH`. An update of
  the program needs no new `weavon trust`. A program that the `PATH` finds in
  the project folder needs its recorded hash, and the message for a changed
  program says to run `weavon trust`.
