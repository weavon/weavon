# Word layout replay

Pass DOCX bytes, a `WordLayoutConfig`, a borrowed `Shaper`, a borrowed `DrawingMlPort` and a mutable `Fuel` to `layout_docx`. The result contains positioned lines, anchors, page summaries, field values, paint atoms, an atom digest and verified RFC 13 JSON. One point is 65,536 scaled points.

Replay commits blocks in document order. An anchor can move down past earlier objects. It cannot move text on a committed line. The default grid snaps absolute output positions to 600 dots per inch. The cursor keeps fractional advances between lines. Compatibility modes 12, 14 and 15 select the 2007, 2010 and 2013 rules. Missing settings and legacy mode 11 use the 2007 rules.

One walker reads the body, table cells, notes, headers and footers. It finds each part through its package relationship. A shared part with no relationship is read under its usual name.

## Content that the layout leaves out

`WordLayoutResult::gaps` lists each kind of skipped element with its count and its number of characters. The freshness of the RFC 13 record is `pending` when the list has an entry and `exact` when it is empty.

- The text inside a text box is a gap. The host draws the shape through `DrawingMlPort`.
- The annotation of a ruby pair is a gap. Its base text is in the layout.
- Embedded objects, legacy pictures and imported parts are gaps.
- Deleted text, text that was moved away and hidden text do not show in Word, so they are not gaps.

A table row with an exact height can hide text. That text stays in the atoms, and the page counts it in `overflow_boxes`.

These properties have no effect yet and make no gap. They are the document grid (`docGrid`), row exceptions (`tblPrEx`), the text direction of a cell and the conditional parts of a table style. Superscript and subscript text keeps the size of its run. Text with `caps` or `smallCaps` keeps the width of the letters in the file.

## Limits

- `default_fuel` allows about 500 dense pages of 96-word paragraphs. Pass a larger `Fuel` for a longer document.
- `usePrinterMetrics` means the active printer in Word. This engine always uses 600 dots per inch.
- A live field in the body keeps the line width of its saved result.
- A floating table inside a cell lies in the text flow of that cell.
- A note that goes on in a column of another width keeps the width of a nested table that is already cut.

## Integration

The host supplies fonts and drawing measurements. `SfntShaper::add_face` accepts borrowed font bytes and a collection index for each family, weight and slant. Its character map and horizontal advances support metric tests. The production host still needs to supply contextual shaping through harfrust and the intended fonts. The drawing integration test shows how to route shapes and chart relationships to the separate DrawingML crate.

The engine uses `no_std` and `alloc`. Some local dependencies use the Rust standard library. The library reads neither files nor the clock. An elapsed time of zero in the wire payload means the caller owns timing. RFC 13 `exact` describes the replay of the current input with the supplied metrics. It makes no claim about agreement with Microsoft Word.

An optimization chooser cannot construct a Word replay profile.

```compile_fail,E0308
use weavon_flow::{WordReplayProfile, OptimizeChooser};
let _ = WordReplayProfile::new(OptimizeChooser::default());
```

## Checks

Run `cargo test --offline` for the fixture tests. The test profile retains debug assertions and uses optimization level 1 for the 20,000 replay pairs. `cargo run --offline --release --example emit_word_fixtures -- OUT` writes layouts to a directory. `bench_word_layout` times two in-memory batches. `e18_digest` prints the digest to check on WebAssembly.

The external controls require the pinned manifest and eleven approved Tika files. Set `WEAVON_TIKA_MANIFEST` to the path of the manifest. Tests report a skip when the variable is not set.

`examples/unicode_conformance.rs` runs the bidirectional and line break rules on the Unicode 18.0 test files. The [Unicode licence](UNICODE-LICENSE.txt) covers those tables.
