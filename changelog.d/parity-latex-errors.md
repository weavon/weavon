### Fixed

- The LaTeX reader handles incomplete commands as Pandoc does. An option without its `]` is text, or an error for a command that needs its argument. A footnote or a definition without its `}` stops with the error message of Pandoc. An accent command without an argument, such as `\H` or `\'`, gives its mark.
- The LaTeX reader keeps the spaces at the ends of a citation option such as `\cite[see ]{key}`, as Pandoc does.
- The LaTeX reader keeps the text after a `[` without its `]` that follows `\\`, `\par` or `\item`, as Pandoc does.
- The LaTeX reader pairs the braces of `$` math only, and reads a `$$` without its end in the same group as empty math, as Pandoc does.
- Read LaTeX options in less time, and read an option of each length in `\cites`, as Pandoc does.
