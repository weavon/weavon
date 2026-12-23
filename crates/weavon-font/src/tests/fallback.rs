use std::sync::Arc;

use super::{font, square};
use crate::subset::build_cmap;
use crate::*;

fn make_face(chars: &[char]) -> Arc<FaceData> {
    let mut sorted = chars.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut glyphs = vec![square()];
    let mut pairs = Vec::with_capacity(sorted.len());
    for (idx, &c) in sorted.iter().enumerate() {
        glyphs.push(square());
        pairs.push((u32::from(c), u16::try_from(idx + 1).expect("gid")));
    }
    let bytes = font(&glyphs, build_cmap(&pairs).expect("cmap"), Vec::new());
    Arc::new(FaceData::new(bytes, &FontLimits::default()).expect("parse face"))
}

#[test]
fn combining_mark_cluster_stays_in_one_font() {
    // Primary has 'q' and 'a', lacks combining dot above U+0307.
    let primary = make_face(&['a', 'q']);
    // Fallback has both 'q' and U+0307.
    let fallback = make_face(&['q', '\u{0307}']);
    let mut chain = FallbackChain::new();
    chain.push(Arc::clone(&fallback), FallbackTier::CharacterScript);
    chain.push(Arc::clone(&primary), FallbackTier::Selected);
    chain.sort_by_tier();
    assert_eq!(chain.entries()[0].tier, FallbackTier::Selected);
    assert_eq!(chain.entries()[1].tier, FallbackTier::CharacterScript);

    let stack = chain.to_font_stack();
    let run = "aq\u{0307}";
    let shaped = shape(run, &stack, Direction::Ltr);
    assert!(shaped.missing_chars.is_empty());
    assert_eq!(shaped.glyphs.len(), 3);
    // 'a' uses Selected (face 0), while BOTH 'q' and U+0307 stay together in face 1.
    assert_eq!(shaped.glyphs[0].face, 0);
    assert_eq!(shaped.glyphs[1].face, 1);
    assert_eq!(shaped.glyphs[2].face, 1);
    let extracted: String = shaped
        .glyphs
        .iter()
        .map(|g| &run[g.cluster.clone()])
        .collect();
    assert_eq!(extracted, run);
}

#[test]
fn emoji_skin_tone_zwj_and_variation_sequences_stay_in_one_font_and_preserve_text() {
    // Primary covers only ASCII and 👍 (without skin tone) and 👩 (without 💻).
    let primary = make_face(&['A', '👍', '👩']);
    // Emoji fallback covers the full sequences and variation base ☺.
    let emoji = make_face(&['👍', '🏽', '👩', '💻', '☺']);

    let mut chain = FallbackChain::new();
    chain.push(primary, FallbackTier::Selected);
    chain.push(emoji, FallbackTier::CharacterScript);
    let stack = chain.to_font_stack();

    // Skin-tone modifier sequence stays in face 1 (not split 0 + 1).
    let skin = "👍🏽";
    let shaped_skin = shape(skin, &stack, Direction::Ltr);
    assert!(shaped_skin.missing_chars.is_empty());
    assert_eq!(shaped_skin.glyphs.len(), 2);
    assert!(shaped_skin.glyphs.iter().all(|g| g.face == 1));
    let skin_text: String = shaped_skin
        .glyphs
        .iter()
        .map(|g| &skin[g.cluster.clone()])
        .collect();
    assert_eq!(skin_text, skin);

    // ZWJ sequence stays in face 1 and preserves U+200D in cluster spans.
    let zwj = "👩‍💻";
    let shaped_zwj = shape(zwj, &stack, Direction::Ltr);
    assert!(shaped_zwj.missing_chars.is_empty());
    assert_eq!(shaped_zwj.glyphs.len(), 2);
    assert!(shaped_zwj.glyphs.iter().all(|g| g.face == 1));
    let zwj_text: String = shaped_zwj
        .glyphs
        .iter()
        .map(|g| &zwj[g.cluster.clone()])
        .collect();
    assert_eq!(zwj_text, zwj);

    // Variation sequence stays in face 1 and preserves U+FE0E in cluster spans.
    let var = "☺\u{FE0E}";
    let shaped_var = shape(var, &stack, Direction::Ltr);
    assert!(shaped_var.missing_chars.is_empty());
    assert_eq!(shaped_var.glyphs.len(), 1);
    assert_eq!(shaped_var.glyphs[0].face, 1);
    assert_eq!(&var[shaped_var.glyphs[0].cluster.clone()], var);
}

#[test]
fn a_selector_or_the_character_tells_the_form_of_a_pictograph() {
    for picture in [
        "😀",
        "✅",
        "❤\u{FE0F}",
        "1\u{FE0F}\u{20E3}",
        "🇫🇷",
        "👩\u{200D}💻",
    ] {
        assert!(prefers_picture(picture), "{picture}");
    }
    for text in ["❤", "⚠", "✅\u{FE0E}", "1", "A", "→"] {
        assert!(!prefers_picture(text), "{text}");
    }
}
