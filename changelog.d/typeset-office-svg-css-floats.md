### Added

- The native PDF engine places floating figures. A figure with a `latex-placement` attribute such as `htbp`, which the LaTeX reader gives, stays in the text when it fits. Otherwise the text goes on, and the figure goes to the top, to the foot or to a page of its own. `H` keeps the figure in the text. Floats keep their order, and a forced page break puts them before it.
- The PDF style sheet accepts `float: top` and `float: bottom` for figures and tables.
- The PDF style sheet accepts `string(name, first-except)` in a margin box, which leaves the running string out of the page that sets it. It also accepts the values `recto` and `verso` of `break-before`.

### Fixed

- The rules of a named `@page` win over `@page :left`, `@page :right` and `@page :first` for the margin boxes, as they do for the margins. A cover page with `content: none` shows no page number from `@page :right`.
- `@page :nth(An+B of name)` sets the page size and the margins.
