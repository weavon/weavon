### Added

- Div rules apply `font-size`, `line-height`, and `text-align` to the paragraphs inside, so a cover title or contents heading can take its size and alignment from a class.
- Box padding supports independent top, right, bottom, and left values beyond 36 pt, and single-side `border-top`, `border-right`, `border-bottom`, and `border-left` declarations draw that side.
- `string-set` accepts a quoted literal value, and `p` rules apply `margin-top` and `margin-bottom` around paragraphs, collapsing with heading margins.
- An `a` rule sets the link color.

### Fixed

- Named page margins no longer shift the cover text twice or leak the previous named page margins into the next page during multi-pass layout with `target-counter()`.
