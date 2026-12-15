### Added

- In native mode, give `-o` more than one time to write each output from one read of the input. Each output gets the format of its extension, or the format of `-t`, and runs the filters with its own format in `FORMAT`. A change that the filters of one output make does not go to another output. When the conversion of one output fails, Weavon writes no output file. Weavon refuses a list of outputs that names one file two times, names standard output, an input file, or a folder, or has an extension that names no format. In compat mode the last `-o` stays the output, as in Pandoc.
