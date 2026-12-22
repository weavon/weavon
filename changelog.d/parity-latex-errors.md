### Fixed

- The LaTeX reader handles incomplete commands as Pandoc does. An option without its `]` is text, or an error for a command that needs its argument. A footnote or a definition without its `}` stops with the error message of Pandoc. An accent command without an argument, such as `\H`, gives its combining mark.
- The LaTeX reader keeps the spaces at the ends of a citation option such as `\cite[see ]{key}`, as Pandoc does.
