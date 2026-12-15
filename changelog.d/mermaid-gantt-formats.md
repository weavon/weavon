### Changed

- A Gantt `dateFormat` reads `YYYY`, `MM` and `DD` in any order with `-`, `/`
  or `.` separators, and an unsupported format is an error instead of a
  guessed field order.
- A Gantt `axisFormat` expands the d3 date specifiers, such as `%A`, `%e`,
  `%j`, `%U` and `%W`.
