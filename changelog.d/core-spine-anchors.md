### Added

- Add `weavon_core::spine`. A `Spine` lists the parts of one revision with the positional locator, the SHA-256 of the text and the native anchor of each part. A `NativeAnchor` is a Word paragraph, a PowerPoint shape, an HTML or EPUB id, or an Excel defined name.
- `Spine::resolve` applies rules 7 to 14 of `docs/adr/0012-revisions-and-anchors.md`. It refuses a stale locator with `E_ADDRESS_STALE`, and the message names the expected and the current SHA-256. It uses an `AnchorHint` only when exactly one part has the anchor and the text of that part has the SHA-256 of the hint.
- `Spine::diff_moves` gives the `moves` of a `Receipt` for each part that has a unique anchor and a new locator.
