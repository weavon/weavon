### Added

- Import names from a Typst file or a Typst module, such as `#import "file.typ": a, b as c`, `#import "file.typ": *` and `#import "file.typ" as m`. A file keeps its own names and settings. Weavon still refuses absolute paths, parent folders, packages and links that lead out of the folder of the document.
- Evaluate more Typst functions, such as `type`, `repr`, `assert.eq`, `str.to-unicode` and the number functions of `calc`. Also evaluate more methods of texts, arrays and dictionaries, such as `enumerate`, `flatten`, `slice`, `push`, `pop`, `insert` and `remove`.
- Change an item inside Typst arrays and dictionaries, also when they are nested, such as `data.rows.at(0).name = "x"` and `data.rows.push(1)`.

### Fixed

- Read `#h(1em)` in a Typst equation as a space, and bare names such as `arrow` as their commands, as Pandoc does.
- Write the TeX of Typst operators, relations, brackets, texts, accents, limits and nested fractions with the same spaces and braces as Pandoc.
- Read Typst equations with more than one row or column as Pandoc reads them, also with a line break at the end.
- Join the numbers of a Typst code block as text, and compare Typst types, arrays and dictionaries by value.
- Keep the next lines of a Typst list item in the item when they have a larger indent than its marker.
- Keep a Typst paragraph in one piece when a line in it holds only a comment, and start a new paragraph between two files or content blocks that end with a line break.
- Join the arrays that a Typst loop gives into one array, and write an array or a dictionary in the text as Pandoc does.
- Keep the text that a Typst loop joins as text, so that `len` and `type` give the results that Pandoc gives. Insert `none` when `insert` gets no value.
- Compare Typst values of different types as not equal, and round to zero digits as an integer.
