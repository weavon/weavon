### Added

- Add `weavon_core::locator`, which reads and prints the locators of `docs/adr/0002-locators.md`. `Loc` reads a command argument as a plain path or a locator, and `Part::check_family` refuses a form that the format family does not have.
- Add `weavon_core::byte_source::ByteSource` for reads at an offset, with `SliceSource`, `FileByteSource` and `BoundedByteSource`.
- Add `weavon_core::revision` with `Revision`, `Selection` and `Receipt` for the edits of a source. `Receipt::to_json` writes the same bytes for the same receipt.
- Add `DiagnosticEntry` and `render_diagnostics_envelope` to `weavon_core::diagnostics`. They write the `loc` and `fix` fields of `docs/adr/0011-errors.md` in the root object `weavon.diagnostics` of `docs/adr/0003-stability.md`. `DiagnosticEntry::with_secondary` and `DiagnosticEntry::with_secondary_loc` add an item of `secondary` with a `loc`.
