### Fixed

- `pandoc.scaffolding.Writer` handles options, separators, templates and errors as Pandoc does.
- A custom format can give its `Extensions` and `Template` as functions.
- A template that a Lua script fills keeps its line breaks and indentation.
- A classic custom writer gets the format of raw text in lower case.
- `pandoc.write_classic` appends the result of `Doc` to a `body` of the metadata or of the variables.
- A custom format with a large `Extensions` table loads faster, and the time limit applies while it loads.
- A custom reader or writer that reaches the step limit gives the exit code 83, as a filter does.
- The run limits of a Lua script and the captures of LPeg stay in force when the script changes metatables with the `debug` library.
