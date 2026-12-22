### Added

- The `weavon-font` library reads the OpenType `MATH` table. `Face::math` gives the constants, the glyph corrections, the corner kerning, and the parts of a stretched glyph.
- The `weavon-font` library reads the axes, the named instances, and the normalized coordinates of a variable font with `Face::variations`.
- The `weavon-font` library reads color glyphs. `Face::color_glyph` gives the paint steps of `COLR` version 0 and 1 with the colors of `CPAL`, and `Face::glyph_bitmap` gives the PNG images of `sbix` and `CBDT`.
- The `weavon-font` library reads the embedding permissions of a font. `EmbeddingRights::method` tells a program to embed a subset, the whole font, or outlines.
- The optional feature `shaper-harfrust` of the `weavon-font` library adds `shape_harfrust`, which shapes complex scripts such as Devanagari, Thai, and Hebrew with all `GSUB` and `GPOS` lookups. The `weavon` program does not use this feature.
