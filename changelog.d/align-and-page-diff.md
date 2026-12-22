### Added

- The crate `weavon-align` compares two documents. Each change record has a type, the address and the text of both sides, and one identifier for the two ends of a move. A changed table cell tells a new formula from a new value.
- The crate `weavon-align` merges two edited copies of one document. Changes that collide become marked conflicts that keep the content of both sides.
- The crate `weavon-align` puts the clauses of many documents in one matrix, as JSON or as a table.
- The crate `weavon-align` checks quotes and references against their sources. It finds altered numbers, negations and words, quotes of a different source, wrong pages and references with no source.
- The crate `weavon-pages` compares the boxes of two lists of pages with a tolerance in points, and it gives each page a layout fingerprint.
