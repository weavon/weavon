//! Fallback chain data model, script classification, and grapheme-cluster lookup.
//!
//! # Data Shape
//!
//! A fallback chain for one run of text is a [`FallbackChain`]: an ordered list
//! of [`FallbackEntry`] values (`face`, `tier`, `scale`) sorted by
//! [`FallbackTier`] in strict preference order:
//!
//! 1. [`FallbackTier::Selected`] — the font that the document or the user
//!    selected (`mainfont`, `monofont`, `CJKmainfont`, `pdf-font`, or the
//!    bundled core face when none was selected).
//! 2. [`FallbackTier::SameFamilyStyle`] — faces of the same family and matching
//!    style (bold, italic, or regular companions of a selected or matched family).
//! 3. [`FallbackTier::DocumentScriptLang`] — fonts for the script and language
//!    of the document (for example Simplified Chinese vs Traditional Chinese vs
//!    Japanese vs Korean, or the document's declared BCP-47 script).
//! 4. [`FallbackTier::CharacterScript`] — dedicated fonts for the [`ScriptId`]
//!    of the grapheme cluster being resolved.
//! 5. [`FallbackTier::LastResort`] — pan-Unicode catch-all fonts with real
//!    glyphs (excluding placeholder-box fonts such as macOS `LastResort`).
//!
//! Within each tier, relative order is preserved (for example matching
//! typographic class — serif with serif, sans with sans, mono with mono —
//! matching weight, and subsettable TrueType ahead of non-subsettable CFF).
//!
//! # Selection Rule
//!
//! Lookup operates on each extended grapheme cluster ([`grapheme_clusters`],
//! UAX #29) rather than on individual Unicode scalar values:
//!
//! - A base letter and its combining marks (such as `q` + `U+0307`), an emoji
//!   modifier sequence (such as `👍🏽`), an emoji ZWJ sequence (such as `👩‍💻`),
//!   and a variation sequence (such as `☺\u{FE0E}`) form a single cluster.
//! - [`FallbackChain::resolve_cluster`] (and [`crate::FontStack::resolve_cluster`])
//!   picks the first face in the chain whose `cmap` covers every visible
//!   (non-ignorable) code point in the cluster so the entire cluster stays in
//!   one font.
//! - Only if no single face in the chain covers every visible code point of the
//!   cluster does shaping fall back to per-code-point resolution.
//! - Cluster-internal variation selectors (`U+FE00..=U+FE0F`,
//!   `U+E0100..=U+E01EF`), tag characters (`U+E0020..=U+E007F`), and emoji
//!   `U+200D` (ZWJ) remain attached to the preceding glyph's cluster byte range
//!   so PDF `/ToUnicode` maps recover the original source text verbatim.

use std::ops::Range;
use std::sync::Arc;

use weavon_ast::SortColdFn as _;

use crate::emoji::is_sequence_part;
use crate::facedata::FaceData;
use crate::grapheme::{self, classes, is_extended_pictographic};
use crate::properties::{self, flags};
pub use crate::script::ScriptId;

/// Preference tier of a face inside a [`FallbackChain`].
///
/// The enum order is the fallback priority order: smaller variants win.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FallbackTier {
    /// The font that the document or the user selected.
    Selected = 0,
    /// Fonts of the same family and matching style.
    SameFamilyStyle = 1,
    /// Fonts for the script and language of the document.
    DocumentScriptLang = 2,
    /// Dedicated fonts for the script of the grapheme cluster.
    CharacterScript = 3,
    /// Pan-Unicode catch-all font with real glyphs.
    LastResort = 4,
}

/// One face in a [`FallbackChain`], paired with its selection tier and optical
/// size correction factor relative to the primary font.
#[derive(Clone, Debug)]
pub struct FallbackEntry {
    /// The parsed font program.
    pub face: Arc<FaceData>,
    /// The fallback tier that placed this face in the chain.
    pub tier: FallbackTier,
    /// Multiplicative font-size correction (`1.0` for no scaling) so x-height
    /// or ideographic height aligns with the primary font.
    pub scale: f64,
}

/// Ordered fallback chain for one run of text.
///
/// Faces are ordered by [`FallbackTier`] (stable within each tier). Lookups
/// resolve whole grapheme clusters so base characters, combining marks,
/// variation selectors, and emoji sequences stay in one font.
#[derive(Clone, Debug, Default)]
pub struct FallbackChain {
    entries: Vec<FallbackEntry>,
}

impl FallbackChain {
    /// Creates an empty fallback chain.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a face at `tier` with unit scale (`1.0`).
    pub fn push(&mut self, face: Arc<FaceData>, tier: FallbackTier) {
        self.push_scaled(face, tier, 1.0);
    }

    /// Appends a face at `tier` with an explicit optical size `scale`.
    pub fn push_scaled(&mut self, face: Arc<FaceData>, tier: FallbackTier, scale: f64) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        self.entries.push(FallbackEntry { face, tier, scale });
    }

    /// Sorts entries by [`FallbackTier`], preserving insertion order within
    /// each tier.
    pub fn sort_by_tier(&mut self) {
        self.entries.sort_cold_fn(|a, b| a.tier.cmp(&b.tier));
    }

    /// Returns the ordered entries of the chain.
    pub fn entries(&self) -> &[FallbackEntry] {
        &self.entries
    }

    /// Returns the number of entries in the chain.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the chain has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the index of the preferred entry in the chain whose face covers
    /// every visible code point in `cluster`, matching [`picture_form`] when
    /// possible and falling back to the first covering face.
    ///
    /// Returns `None` if `cluster` has no visible code points or if no single
    /// face covers all of them.
    pub fn resolve_cluster(&self, cluster: &str) -> Option<usize> {
        resolve_cluster_in_faces(self.entries.iter().map(|e| &e.face), cluster)
    }

    /// Builds a [`crate::FontStack`] carrying the faces in chain order.
    pub fn to_font_stack(&self) -> crate::FontStack {
        let mut stack = crate::FontStack::new();
        for entry in &self.entries {
            stack.push(Arc::clone(&entry.face));
        }
        stack
    }
}

/// Resolves a grapheme cluster against an ordered sequence of faces, returning
/// the index of the first face that covers every visible (non-ignorable) code
/// point in `cluster`.
pub(crate) fn resolve_cluster_in_faces<'a>(
    faces: impl Iterator<Item = &'a Arc<FaceData>>,
    cluster: &str,
) -> Option<usize> {
    let mut visible_count = 0usize;
    let mut stack_buf = ['\0'; 8];
    let mut heap_buf = Vec::new();
    for c in cluster.chars() {
        if is_cluster_visible(c) {
            if visible_count < stack_buf.len() {
                stack_buf[visible_count] = c;
            } else {
                if heap_buf.is_empty() {
                    heap_buf.extend_from_slice(&stack_buf);
                }
                heap_buf.push(c);
            }
            visible_count += 1;
        }
    }
    if visible_count == 0 {
        return None;
    }
    let needed: &[char] = if heap_buf.is_empty() {
        &stack_buf[..visible_count]
    } else {
        &heap_buf
    };
    let picture = picture_form(cluster);
    let mut fallback = None;
    for (idx, face_data) in faces.enumerate() {
        let face = face_data.face();
        if needed.iter().all(|&c| face.glyph(c).is_some()) {
            if picture.is_none_or(|picture| face.has_pictures() == picture) {
                return Some(idx);
            }
            fallback.get_or_insert(idx);
        }
    }
    fallback
}

impl ScriptId {
    /// Classifies a Unicode scalar value into its [`ScriptId`].
    pub fn of(c: char) -> Self {
        if c.is_ascii_alphabetic() {
            Self::Latin
        } else {
            properties::script(c)
        }
    }

    /// Returns the primary script of a grapheme cluster.
    ///
    /// Prefers the first non-`Other` visible code point in `cluster`, with
    /// emoji sequences (`U+1F3FB..=U+1F3FF`, `U+FE0F`, or `U+200D` with
    /// pictographs) classified as [`ScriptId::Emoji`].
    pub fn for_cluster(cluster: &str) -> Self {
        let mut first_specific = None;
        for c in cluster.chars() {
            if is_emoji_modifier(c) || c == '\u{FE0F}' {
                return Self::Emoji;
            }
            if !is_cluster_visible(c) {
                continue;
            }
            let s = Self::of(c);
            if s == Self::Emoji {
                return Self::Emoji;
            }
            if first_specific.is_none() && s != Self::Other {
                first_specific = Some(s);
            }
        }
        first_specific.unwrap_or(Self::Other)
    }
}

/// Returns `true` when `c` is a visible (non-ignorable) character that must be
/// mapped by a font's `cmap` table for cluster coverage.
pub fn is_cluster_visible(c: char) -> bool {
    !is_ignorable_char(c)
}

/// Returns `true` for control, format, and variation-selector characters that
/// do not draw standalone glyphs.
pub(crate) fn is_ignorable_char(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0000..=0x001F
            | 0x007F..=0x009F
            | 0x00AD
            | 0x034F
            | 0x061C
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xE0000..=0xE0FFF
    )
}

/// Returns `true` for variation selectors and tag characters that belong to
/// the preceding glyph's Unicode text in `/ToUnicode` even though they draw no
/// glyph of their own.
pub(crate) fn is_preserved_variation_or_tag(c: char) -> bool {
    matches!(
        u32::from(c),
        0xFE00..=0xFE0F | 0xE0020..=0xE007F | 0xE0100..=0xE01EF
    )
}

/// Returns `true` for Emoji Fitzpatrick skin-tone modifiers (`U+1F3FB..=U+1F3FF`).
fn is_emoji_modifier(c: char) -> bool {
    matches!(u32::from(c), 0x1F3FB..=0x1F3FF)
}

/// Returns `true` for Unicode `Regional_Indicator` code points (`U+1F1E6..=U+1F1FF`).
fn is_regional_indicator(c: char) -> bool {
    matches!(u32::from(c), 0x1F1E6..=0x1F1FF)
}

/// Returns `true` when a reader expects a picture for a cluster, and not a
/// glyph in the color of the text.
///
/// U+FE0F asks for a picture, and U+FE0E asks for text. Without them, the
/// property `Emoji_Presentation` decides for a character of the Basic
/// Multilingual Plane, and each pictograph above it is a picture.
pub fn prefers_picture(cluster: &str) -> bool {
    let mut text_vs = false;
    let mut pic = false;
    for c in cluster.chars() {
        if c == '\u{FE0F}' {
            return true;
        }
        text_vs |= c == '\u{FE0E}';
        pic |= properties::flags(c) & flags::PICTURE != 0;
    }
    !text_vs && pic
}

/// Returns [`prefers_picture`] for a cluster that can be a picture. The result
/// is `None` for other text, for example a letter, because each font has only
/// one form of it.
pub fn picture_form(cluster: &str) -> Option<bool> {
    let has_forms = cluster.chars().any(|c| {
        matches!(c, '\u{FE0E}' | '\u{FE0F}') || is_extended_pictographic(c) || is_sequence_part(c)
    });
    has_forms.then(|| prefers_picture(cluster))
}

/// Returns `true` when UAX #29 keeps two Hangul characters in one cluster
/// (GB6, GB7 and GB8).
fn is_hangul_sequence(prev: char, prev_cls: u8, curr: char, curr_cls: u8) -> bool {
    let prev_syl = matches!(prev, '\u{AC00}'..='\u{D7A3}');
    let prev_lv = prev_syl && (u32::from(prev) - 0xAC00).is_multiple_of(28);
    let curr_syl = matches!(curr, '\u{AC00}'..='\u{D7A3}');
    (prev_cls == classes::HANGUL_L
        && (matches!(curr_cls, classes::HANGUL_L | classes::HANGUL_V) || curr_syl))
        || ((prev_lv || prev_cls == classes::HANGUL_V)
            && matches!(curr_cls, classes::HANGUL_V | classes::HANGUL_T))
        || ((prev_syl || prev_cls == classes::HANGUL_T) && curr_cls == classes::HANGUL_T)
}

/// Segments `text` into extended grapheme cluster byte ranges (UAX #29).
///
/// Keeps base letters with combining marks, Hangul Jamo sequences, variation
/// sequences, emoji modifier sequences (skin tones), emoji ZWJ sequences,
/// regional indicator flag pairs, and CRLF together in one cluster.
pub fn grapheme_clusters(text: &str) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    if text.is_ascii() {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                out.push(i..i + 2);
                i += 2;
            } else {
                out.push(i..i + 1);
                i += 1;
            }
        }
        return out;
    }

    let mut out = Vec::new();
    let mut iter = text.char_indices();
    let Some((mut start, mut prev)) = iter.next() else {
        return out;
    };
    let mut prev_cls = grapheme::class(prev);
    let mut ri_odd = is_regional_indicator(prev);
    let mut ep_state: u8 = u8::from(prev_cls == classes::EXT_PICT);
    let mut incb_state: u8 = u8::from(prev_cls == classes::INCB_CONSONANT);

    for (idx, curr) in iter {
        let curr_cls = grapheme::class(curr);
        let curr_is_ri = is_regional_indicator(curr);
        let join = if prev == '\r' && curr == '\n' {
            true
        } else if prev_cls == classes::CONTROL || curr_cls == classes::CONTROL {
            false
        } else {
            // GB6-GB8 Hangul, GB9 Extend/ZWJ, GB9a SpacingMark, GB9b Prepend,
            // GB9c Indic Conjunct Break, GB11 Extended_Pictographic ZWJ, and
            // GB12-GB13 Regional_Indicator pairs.
            curr_cls == classes::EXTEND
                || curr_cls == classes::SPACING_MARK
                || prev_cls == classes::PREPEND
                || (incb_state == 2 && curr_cls == classes::INCB_CONSONANT)
                || (ep_state == 2 && curr_cls == classes::EXT_PICT)
                || (ri_odd && is_regional_indicator(prev) && curr_is_ri)
                || is_hangul_sequence(prev, prev_cls, curr, curr_cls)
        };

        if join {
            ri_odd = curr_is_ri && !ri_odd;
        } else {
            out.push(start..idx);
            start = idx;
            ri_odd = curr_is_ri;
        }

        ep_state = if curr_cls == classes::EXT_PICT {
            1
        } else if curr == '\u{200D}' {
            if ep_state == 1 { 2 } else { 0 }
        } else if curr_cls == classes::EXTEND {
            if ep_state == 1 { 1 } else { 0 }
        } else {
            0
        };

        incb_state = if curr_cls == classes::INCB_CONSONANT {
            1
        } else if grapheme::is_indic_linker(curr) {
            if incb_state > 0 { 2 } else { 0 }
        } else if curr_cls == classes::EXTEND && curr != '\u{200C}' {
            incb_state
        } else {
            0
        };

        (prev, prev_cls) = (curr, curr_cls);
    }
    out.push(start..text.len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice_clusters(text: &str) -> Vec<&str> {
        grapheme_clusters(text)
            .into_iter()
            .map(|r| &text[r])
            .collect()
    }

    #[test]
    fn segments_combining_marks_emoji_zwj_and_variation_sequences() {
        assert_eq!(slice_clusters("a\r\nb"), vec!["a", "\r\n", "b"]);
        // Base letter + combining mark stays one cluster.
        assert_eq!(slice_clusters("q\u{0307}x"), vec!["q\u{0307}", "x"]);
        // Emoji + skin tone modifier stays one cluster.
        assert_eq!(slice_clusters("hi 👍🏽!"), vec!["h", "i", " ", "👍🏽", "!"]);
        // Emoji ZWJ sequence stays one cluster.
        assert_eq!(slice_clusters("A👩‍💻B"), vec!["A", "👩‍💻", "B"]);
        assert_eq!(slice_clusters("👨‍👩‍👧"), vec!["👨‍👩‍👧"]);
        // Variation sequence stays one cluster.
        assert_eq!(
            slice_clusters("☺\u{FE0E}❤\u{FE0F}"),
            vec!["☺\u{FE0E}", "❤\u{FE0F}"]
        );
        // Regional indicator flag pair stays one cluster.
        assert_eq!(slice_clusters("🇫🇷🇺🇸"), vec!["🇫🇷", "🇺🇸"]);
    }

    #[test]
    fn uax29_boundaries_cover_thaana_control_prepend_indic_spacing_hangul_and_ri() {
        assert_eq!(
            slice_clusters("\u{0780}\u{07A6}a"),
            vec!["\u{0780}\u{07A6}", "a"]
        );
        assert_eq!(slice_clusters("a\u{07A6}b"), vec!["a\u{07A6}", "b"]);
        assert_eq!(slice_clusters("\u{07A6}a"), vec!["\u{07A6}", "a"]);
        assert_eq!(slice_clusters("\0\u{0301}"), vec!["\0", "\u{0301}"]);
        assert_eq!(
            slice_clusters("\u{200B}\u{0301}"),
            vec!["\u{200B}", "\u{0301}"]
        );
        assert_eq!(
            slice_clusters("\u{200B}\u{200D}"),
            vec!["\u{200B}", "\u{200D}"]
        );
        assert_eq!(slice_clusters("\u{0600}a"), vec!["\u{0600}a"]);
        assert_eq!(slice_clusters("\u{0600}\n"), vec!["\u{0600}", "\n"]);
        assert_eq!(slice_clusters("क\u{094D}ष"), vec!["क\u{094D}ष"]);
        assert_eq!(
            slice_clusters("👩\u{0301}\u{200D}💻"),
            vec!["👩\u{0301}\u{200D}💻"]
        );
        assert_eq!(
            slice_clusters("👩\u{0903}\u{200D}💻"),
            vec!["👩\u{0903}\u{200D}", "💻"]
        );
        assert_eq!(
            slice_clusters("\u{1100}\u{1161}\u{11A8}"),
            vec!["\u{1100}\u{1161}\u{11A8}"]
        );
        assert_eq!(slice_clusters("가\u{11A8}"), vec!["가\u{11A8}"]);
        assert_eq!(slice_clusters("각\u{1161}"), vec!["각", "\u{1161}"]);
        assert_eq!(slice_clusters("🇺🇸🇺"), vec!["🇺🇸", "🇺"]);
        assert_eq!(slice_clusters("🇺🇸a🇺🇸"), vec!["🇺🇸", "a", "🇺🇸"]);
    }

    #[test]
    fn fallback_tier_ordering_matches_specification() {
        assert!(FallbackTier::Selected < FallbackTier::SameFamilyStyle);
        assert!(FallbackTier::SameFamilyStyle < FallbackTier::DocumentScriptLang);
        assert!(FallbackTier::DocumentScriptLang < FallbackTier::CharacterScript);
        assert!(FallbackTier::CharacterScript < FallbackTier::LastResort);
    }

    #[test]
    fn script_id_classifies_all_required_scripts() {
        assert_eq!(ScriptId::of('A'), ScriptId::Latin);
        assert_eq!(ScriptId::of('Ω'), ScriptId::Greek);
        assert_eq!(ScriptId::of('Ж'), ScriptId::Cyrillic);
        assert_eq!(ScriptId::of('Ա'), ScriptId::Armenian);
        assert_eq!(ScriptId::of('ა'), ScriptId::Georgian);
        assert_eq!(ScriptId::of('א'), ScriptId::Hebrew);
        assert_eq!(ScriptId::of('م'), ScriptId::Arabic);
        assert_eq!(ScriptId::of('न'), ScriptId::Devanagari);
        assert_eq!(ScriptId::of('ก'), ScriptId::Thai);
        assert_eq!(ScriptId::of('中'), ScriptId::Han);
        assert_eq!(ScriptId::of('あ'), ScriptId::Kana);
        assert_eq!(ScriptId::of('한'), ScriptId::Hangul);
        assert_eq!(ScriptId::of('～'), ScriptId::FullwidthPunct);
        assert_eq!(ScriptId::of('𝐀'), ScriptId::Math);
        assert_eq!(ScriptId::of('→'), ScriptId::Symbols);
        assert_eq!(ScriptId::of('┌'), ScriptId::Symbols);
        assert_eq!(ScriptId::of('👍'), ScriptId::Emoji);
        assert_eq!(ScriptId::for_cluster("👍🏽"), ScriptId::Emoji);
        assert_eq!(ScriptId::for_cluster("👩‍💻"), ScriptId::Emoji);
    }
}
