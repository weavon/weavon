# weavon-font-subset

Create a static OpenType font, a glyph map and PDF embedding data from a font or a collection face. The library uses `no_std`, `alloc` and the local `weavon-base` crate. It forbids unsafe code.

## Create a subset for shaping

```rust
use weavon_font_subset::{subset, Fuel, Result, Subset, SubsetRequest};

fn heading(font: &[u8]) -> Result<Subset> {
    let mut request = SubsetRequest::text("Résumé • 東京");
    request.face_index = 0;
    let mut fuel = Fuel::new(128 << 20, 100_000_000, 32);
    subset(font, &request, &mut fuel)
}
```

Set `request.variations.insert(*b"wght", 700 << 16)` for a weight axis. Coordinates use signed 16.16 design units. Missing axes take the font default. The instancer clamps values to the font's range. Check `report.coordinates` for the values it used.

`FullLayout` keeps live GSUB, GPOS, GDEF and MATH data. Restrict `features` to a set of four-byte tags to select features. An empty set disables all features. When the source has `kerx`, the subsetter converts its static format 0 pairs to `kern` and ignores the source `kern`. Otherwise it keeps format 0 pairs from `kern`. Empty script and language records preserve the source font's fallback rules.

The subset includes mirrored characters, canonical compositions and decompositions, Thai and Lao vowel parts, and the hyphen fallback for U+2011 when available. Supply both the base character and the selector in `codepoints` to keep a variation sequence. Direct Unicode mappings take priority. The subsetter also reads Microsoft Symbol mappings and their aliases between U+0020 through U+00FF and U+F020 through U+F0FF.

Glyph zero stays at zero. The other glyphs get dense IDs in source order. The subsetter follows substitutions, components, colour layers and math assemblies until the glyph set and inferred text stop changing. A set of characters has no order, so it can admit compositions beyond those in the original string.

Set `keep_names` for format 2 PostScript glyph names. Set `keep_hints` for hint programs and the instance's control values. Full layout preserves copyright, licence and licence URL records in the name table.

## Embed a shaped run in a PDF

Shape the text with the original font. When you have the source text for each glyph, use the original IDs and text directly.

```rust
use weavon_font_subset::{SubsetProfile, SubsetRequest};

let request = SubsetRequest::shaped([(42, "fi"), (7, " "), (85, "一")]);
assert_eq!(request.profile, SubsetProfile::PdfCompact);
assert_eq!(request.unicode[&42], ['f', 'i']);
```

`shaped` keeps the first nonempty string supplied for each ID. An empty string leaves the mapping open to inference. A CMap has one text sequence per character code. If one glyph represents different strings or a cluster spans several glyphs, use PDF `/ActualText` for that span.

You can also start with `SubsetRequest::text`, add the shaped IDs to `glyph_ids` and select `SubsetProfile::PdfCompact`. This profile keeps the requested glyphs and their drawing dependencies. It uses GSUB for text inference and omits live layout, hints and glyph names.

Explicit `unicode` entries take priority. The subsetter then uses requested characters, GSUB text and finally the reverse character map. The reverse lookup skips controls and prefers characters without compatibility decompositions. It can expand presentation forms when the requested characters supply their parts. An unknown mapping has no ToUnicode entry. A format 13 cmap can assign the same glyph to an entire range. Supply the text for these glyphs because the range alone cannot identify it.

1. Call `subset` and translate each original ID with `old_to_new`. Encode each new ID as a two-byte big-endian code.
2. Embed `font` as the font program. Use `widths` for the CIDFont's `/W` entry and `to_unicode` for the `/ToUnicode` stream. Keep the original shaping positions.
3. Add the fields in `descriptor` to the `/FontDescriptor` dictionary. Supply `/FontName` as the same PDF name used for the CIDFont's `/BaseFont`, including the subset prefix. Supply the integer `/Flags` bit mask for the embedded face and its encoding. Choose the symbolic or nonsymbolic bit and set applicable traits such as fixed pitch, serif and italic. The library estimates `/StemV` from weight.

## Formats and errors

The library reads TrueType, CFF 1 and collections. Both outline paths keep vertical metrics and remap `VORG` exceptions. TrueType instances support version 1 axis segment maps, `gvar`, `cvar`, HVAR, MVAR and layout variation indices. Static TrueType points have integer coordinates. Live variable drawing can use fractional coordinates.

Colour support covers `sbix` images and their duplicate and flip records, CBDT formats 17 through 19 with CBLC, COLR version 0 layers, CPAL palettes and uncompressed UTF-8 SVG documents. A selected COLR version 1 paint or a compressed SVG document that needs new glyph IDs returns `Error::Unsupported` with its table tag. The library copies image payloads without decoding them.

Apple `morx` rules do not survive live subsetting. Shape with the original and use `PdfCompact` for these runs. CFF2, version 2 axis maps and the Type 2 `random` operator return `Unsupported`. Legacy four-operand `endchar` composites retain their name-keyed CFF charset. The subsetter omits feature parameter metadata such as stylistic set names.

Check `report.unmapped_codepoints` for requested characters without direct mappings. A shaper can still display some of them through decomposition or fallback. Check `report.dropped_subtables` for unreadable optional layout data and unsupported kerning subtables. Each entry gives the tag, lookup index and subtable index. Indices start at zero. Both `kern` and `kerx` use lookup zero. A whole omitted table uses `u16::MAX` for both indices.

`Fuel` charges work, storage and nesting. Pass one budget through the document. Budget exhaustion returns `Error::Budget`. The parser caps input at 256 MiB and recursive calls at 32 levels. Nested contextual substitutions use a separate work stack charged against the storage and step budgets. Unrepresentable offsets and numeric values return `Error::Limit`. Invalid required data can return `Invalid`, `BadGlyph` or `Cycle`. A missing required table returns `Missing`.

The report includes input and output sizes, their ratio, unpadded table lengths, retained glyphs, removed CFF routines and SHA-256 digests. The [Unicode 17.0.0 data](https://www.unicode.org/Public/17.0.0/ucd/) in this crate uses the [Unicode licence](LICENSE-UNICODE).
