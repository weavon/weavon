### Fixed

- Read a LaTeX `description` with content before its first `\item`, such as `\tightlist`, as a `Div`, as Pandoc does. In a different list, leave out such a `description`, as Pandoc does.
- Read a LaTeX list or table that is not valid again as an unknown environment, and leave it out up to the first `\end` of its name, as Pandoc does.
- Count the notes, theorems, figures, tables and header identifiers of a LaTeX environment that the reader reads again one time.
- Stop at the time limit also while the LaTeX reader splits a long text into tokens and while it reads a long option.
