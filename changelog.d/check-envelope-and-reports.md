### Fixed

- `--envelope` now also checks each file that the document includes or that a chart reads. The `verdict`, `complete` and `findings` values cover these files.
- `weavon check --checks audit,injection` now writes one JSON object with the fields `findings` and `audit`, or one SARIF document with two runs. Before, it wrote two documents one after the other.
- `weavon check --evidence` now stores standard input as `source/input`.
- The contact sheet of `weavon check` for a PDF now gets its scale from the largest page, not from the first page.
