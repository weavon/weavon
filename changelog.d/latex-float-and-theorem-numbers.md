### Fixed

- The LaTeX reader numbers a `\ref` to a `table` float as Pandoc does. The float adds one to the table count for each table in it, and its label gets the last number. A `table` float with no table gives its label no number.
- The LaTeX reader numbers a theorem with a shared counter as Pandoc does. The count goes up only when the shared name is a theorem at the time of use. Otherwise each number is 1, for example with `\newtheorem{thm}[table]{Theorem}`.
