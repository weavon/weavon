### Fixed

- The LaTeX reader handles incomplete commands as Pandoc does. An option without its `]` is text, or an error for a command that needs its argument. A footnote or a definition without its `}` stops with the error message of Pandoc. An accent command without an argument, such as `\H` or `\'`, gives its mark.
- The LaTeX reader keeps the spaces at the ends of a citation option such as `\cite[see ]{key}`, as Pandoc does.
- The LaTeX reader keeps the text after a `[` without its `]` that follows `\\`, `\par` or `\item`, as Pandoc does.
- The LaTeX reader pairs the braces of `$` math only, and reads a `$$` without its end in the same group as empty math, as Pandoc does.
- Read LaTeX options in less time, and read an option of each length in `\cites`, as Pandoc does.
- The LaTeX reader looks for the end of an option, a group and a formula only in the branch that a conditional chooses, as Pandoc does.
- The LaTeX reader ends a conditional at its `\fi` when a command such as `\ifthenelse` or `\ifpdf` comes before the `\fi`, as Pandoc does.
- The LaTeX reader reads a `(...)` note of `\cites` as inlines without a length limit, and gives the source text of a citation without repeated letters, as Pandoc does.
- The LaTeX reader keeps an open `[` after `\begin{otherlanguage}` as text, and does not expand a macro with an optional argument before an open `[`, as Pandoc does.
- The LaTeX reader reports a `}` without its `{` in `$` math, as Pandoc does. In a figure it leaves out the figure and reads the text after it. It also reads a `$$` without its end before a macro as empty math.
- The LaTeX reader reads a blank line after the option of `\\` as a part of the line break, as Pandoc does.
- The LaTeX reader applies the conditional of a macro such as `\def\t{\iftrue}` in an option, as Pandoc does.
- The LaTeX reader reads `\ifthenelse` and `\ifpdf` as commands also after many `\newif` definitions, as Pandoc does.
- A character after an option that ends in a branch of a conditional is no longer a citation key, as in Pandoc.
- The LaTeX reader looks for the end of `$` math in macros in less time, and stops at the time limit also inside a paragraph.
