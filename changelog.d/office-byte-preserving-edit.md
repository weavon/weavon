### Added

- `weavon-office` adds the `edit` module. `edit_pptx` and `edit_xlsx` take the bytes of a file and return the bytes of the edited file. Each archive entry that the edit does not change is a byte copy of the input entry, and a changed XML part keeps each byte outside the edited elements.
- Each edit opens its output again before it returns. It checks the untouched entries, the changed XML parts, the reader of the format, and the new content of each target. An edit that fails a check returns `E_VERIFY_FAILED` and no bytes.
- `EditOptions::expect_sha256` refuses an edit of other bytes with `E_ADDRESS_STALE`. Each `EditOutcome` holds a `Receipt` with the changes and the moved locators.
- `PptxEdit` sets or replaces the text of a block `pN/bM` or of a shape on a slide or a notes slide. A match can cross runs, and the runs keep their properties. It also duplicates, deletes, and moves slides.
- `XlsxEdit` writes text, numbers, booleans, formulas, and empty values into a cell range or a defined name, and inserts or deletes rows. Text goes into the cell as an inline string, so the shared strings do not change.
- `fill_pptx` and `fill_xlsx` replace `{{key}}` placeholders, in `FillMode::Strict` or `FillMode::BestEffort`, and return a `FillReport`.
