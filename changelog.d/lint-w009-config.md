### Added

- `weavon lint` runs `W009` when a document declares a bibliography. It reads `--bibliography FILE`, the `bibliography` and `references` of the front matter, and the `bibliography` of a trusted `weavon.yaml`, with the bibliography readers of `--citeproc`. It reads only regular files, and a bibliography of the front matter must be in the project folder of the document. The front matter of standard input can name no bibliography file. A bibliography that cannot be read gives the error `E_BIBLIOGRAPHY`, and `W009` does not run for that document.
- `W008` also finds a cross-reference such as `@fig:missing` in plain text, for example in GFM or CommonMark input. An e-mail address, an escaped `\@` and a citation such as `@smith2020` give no finding, and neither does a key in code, math, a comment, the front matter, an image description or a link destination.
- `lint.rules` in `weavon.yaml` sets a rule to `off`, `warning` or `error`, for example `W007: off`. `--disable` turns a rule off over it, and `--no-config` ignores it.

### Changed

- `weavon lint` stops with an error when the `weavon.yaml` that it finds cannot be read, as a conversion does. Before, it ignored the file.
