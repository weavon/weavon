### Added

- Embedded PDF style sheets now resolve `--*` custom properties with inheritance and `var()` fallbacks, apply `::before` and `::after` generated content with strings, `attr()`, `counter()` and `counters()`, and support `counter-reset` and `counter-increment` on the document tree.
- Embedded PDF style sheets now support `list-style` and `list-style-type` on ordered and unordered lists, including `none` and the common decimal, alphabetic, Roman, and bullet types.
- Native HTML input now preserves paragraph attributes in the element tree, so class, ID and inline style rules on `<p>` elements take effect in the embedded PDF engine.
