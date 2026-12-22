### Fixed

- Highlighted YAML code gives the same tokens as Pandoc for keys, plain text, quoted scalars, block scalars and flow collections. Highlighted Lua code gives the same tokens for blocks, local variables, open strings and invalid operators.
- Highlighted C, C++ and Objective-C code gives the same tokens as Pandoc for macro definitions, attributes, number suffixes, escape sequences and format strings. Highlighted Python code gives the same tokens for string prefixes, replacement fields, docstrings and number suffixes. Highlighted CSS code gives the same tokens for functions, media queries and nested rules.
- Highlighted Markdown code gives the same tokens as Pandoc for lists, tables, block quotes, links and fenced code blocks of each embedded language. Highlighted HTML and Vue code gives the same tokens for the names of elements and attributes.
- Highlighted LaTeX code gives the same tokens as Pandoc for tables, text in formulas, listings and `minted` code in each language.
- Highlighted Ruby and RHTML code gives the same tokens as Pandoc for heredocs, member names, operators and `%` literals. Highlighted C and C++ code between `#if 0` and `#endif` is a comment.
- Highlighted Bash, JavaScript, TOML and XML code gives the same tokens as Pandoc for arithmetic, quoted patterns, function names, quoted table keys and entity values.
