### Added

- The embedded PDF engine lays footnote bodies out at the bottom of the page
  of their marker, under a separator rule, and shortens the body area above
  them; notes on one page stack and a note that does not fit continues on the
  next page. A note taller than the footnote area goes to the Notes section at
  the end. `-V notes=endnotes` (or `-V endnotes`) keeps the Notes section at
  the end of the document.
