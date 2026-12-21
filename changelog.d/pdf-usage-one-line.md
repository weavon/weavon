### Fixed

- `weavon pdf` prints one line that names a bad angle, crop value, information key, number or option, and exits with code 6. Before, it printed the full usage text.
- `weavon edit` names the cell of the formula and the command when `delete-row` or `insert-row` refuses a sheet with a formula, for example `has a formula in D2, and delete-row does not rewrite formulas`.
