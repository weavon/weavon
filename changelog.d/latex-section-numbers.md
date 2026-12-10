### Fixed

- The LaTeX reader numbers a `\ref` to a section, a figure, or a theorem as Pandoc does. A `\section` has one more level after the first `\chapter` or `\chapter*`, a `\part` sets each counter to 0 and gives an empty number, and the figure count belongs to the chapter number.
