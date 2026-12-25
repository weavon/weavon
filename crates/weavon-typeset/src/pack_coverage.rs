//! Exact Unicode scalar coverage of the pinned optional font packs.
//!
//! `data/pack_coverage.tsv` has the ranges of the pinned font `cmap` tables in
//! `weavon_data::fonts::FONT_PACKS`. `W_PDF_GLYPH_MISSING` checks them
//! before suggesting `weavon setup --fonts <pack>`, so a pack is never
//! recommended for a code point it cannot supply.

use crate::cold_tables;

/// Returns `true` when the pinned font pack `pack` (`"cjk"`, `"arabic"`, or
/// `"math"`) maps `c` to a non-zero glyph.
pub(crate) fn covers(pack: &str, c: char) -> bool {
    let table = weavon_ast::match_name! { pack,
        "cjk" => cold_tables::CJK,
        "arabic" => cold_tables::ARABIC,
        "math" => cold_tables::MATH,
        _ => return false,
    };
    cold_tables::class(table, c).is_some()
}
