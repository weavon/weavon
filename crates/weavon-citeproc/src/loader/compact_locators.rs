//! Per-locale locator terms for compact built-in locales.

use crate::gather::one;
use weavon_ast::keyword::Column;
use weavon_ast::slicing::EditExt as _;

use crate::types::{Locale, Term, TermForm};

const TERMS: [(&str, &str, TermForm); 62] = [
    ("bk.", "book", TermForm::Short),
    ("bks.", "book", TermForm::Short),
    ("book", "book", TermForm::Long),
    ("books", "book", TermForm::Long),
    ("c.", "chapter", TermForm::Short),
    ("chap.", "chapter", TermForm::Short),
    ("chaps.", "chapter", TermForm::Short),
    ("chapter", "chapter", TermForm::Long),
    ("chapters", "chapter", TermForm::Long),
    ("col.", "column", TermForm::Short),
    ("cols.", "column", TermForm::Short),
    ("column", "column", TermForm::Long),
    ("columns", "column", TermForm::Long),
    ("fig.", "figure", TermForm::Short),
    ("figs.", "figure", TermForm::Short),
    ("figure", "figure", TermForm::Long),
    ("figures", "figure", TermForm::Long),
    ("fol.", "folio", TermForm::Short),
    ("folio", "folio", TermForm::Long),
    ("folios", "folio", TermForm::Long),
    ("fols.", "folio", TermForm::Short),
    ("l.", "line", TermForm::Short),
    ("ll.", "line", TermForm::Short),
    ("n.", "note", TermForm::Short),
    ("nn.", "note", TermForm::Short),
    ("no.", "issue", TermForm::Short),
    ("nos.", "issue", TermForm::Short),
    ("note", "note", TermForm::Long),
    ("notes", "note", TermForm::Long),
    ("op.", "opus", TermForm::Short),
    ("opera", "opus", TermForm::Long),
    ("opp.", "opus", TermForm::Short),
    ("opus", "opus", TermForm::Long),
    ("para.", "paragraph", TermForm::Short),
    ("paragraph", "paragraph", TermForm::Long),
    ("paragraphs", "paragraph", TermForm::Long),
    ("paras.", "paragraph", TermForm::Short),
    ("part", "part", TermForm::Long),
    ("parts", "part", TermForm::Long),
    ("pt.", "part", TermForm::Short),
    ("pts.", "part", TermForm::Short),
    ("s.v.", "sub-verbo", TermForm::Short),
    ("s.vv.", "sub-verbo", TermForm::Short),
    ("sec.", "section", TermForm::Short),
    ("secs.", "section", TermForm::Short),
    ("section", "section", TermForm::Long),
    ("sections", "section", TermForm::Long),
    ("v.", "verse", TermForm::Short),
    ("verse", "verse", TermForm::Long),
    ("verses", "verse", TermForm::Long),
    ("vol.", "volume", TermForm::Short),
    ("vols.", "volume", TermForm::Short),
    ("volume", "volume", TermForm::Long),
    ("volumes", "volume", TermForm::Long),
    ("vv.", "verse", TermForm::Short),
    ("§", "paragraph", TermForm::Symbol),
    ("§", "section", TermForm::Symbol),
    ("§§", "section", TermForm::Symbol),
    ("¶", "paragraph", TermForm::Symbol),
    ("¶¶", "paragraph", TermForm::Symbol),
    ("p.", "page", TermForm::Short),
    ("pp.", "page", TermForm::Short),
];

const MASKS: [(&str, u64); 60] = [
    ("af-ZA", 0x3f3d06016006a001),
    ("ar", 0x0f00000000000000),
    ("bal-PK", 0x0f00000000000000),
    ("bg-BG", 0x0f00000000000000),
    ("brh-PK", 0x0f00000000000000),
    ("ca-AD", 0x00848ae170a12200),
    ("cs-CZ", 0x0f00820120000000),
    ("cy-GB", 0x3f00060360c00200),
    ("da-DK", 0x0f00820128a62000),
    ("de-AT", 0x0c00000000020000),
    ("de-CH", 0x0c00000000020000),
    ("de-DE", 0x0c00000000020000),
    ("el-GR", 0x0f00000000000000),
    ("en-GB", 0x0000000000000010),
    ("en-US", 0x0000000000000010),
    ("es-CL", 0x0000000040000000),
    ("es-ES", 0x0000000040000000),
    ("es-MX", 0x00001000c1000000),
    ("et-EE", 0x0f00060140a00000),
    ("eu", 0x0d00020000200000),
    ("fa-IR", 0x0f00000000000000),
    ("fi-FI", 0x0f00060120060000),
    ("fr-CA", 0x0000000000000010),
    ("fr-FR", 0x0000000000000010),
    ("gl-ES", 0x0f7c888120ac2200),
    ("he-IL", 0x0f00060000000000),
    ("hi-IN", 0x0f4edfdbe7fa7663),
    ("hr-HR", 0x0f00060000020000),
    ("hu-HU", 0x0f00000000020000),
    ("id-ID", 0x0f14060362060001),
    ("is-IS", 0x0f00860000200000),
    ("it-IT", 0x0800040000020000),
    ("ja-JP", 0x0f00000000000000),
    ("km-KH", 0x0f4f8e8362ac2221),
    ("ko-KR", 0x0f33666158ad998c),
    ("la", 0x0f00000161622200),
    ("lij-IT", 0x0f44868000802200),
    ("lt-LT", 0x0f00000000000000),
    ("lv-LV", 0x1f00000020040000),
    ("mn-MN", 0x0f33666558ad8180),
    ("ms-MY", 0x0f00060122060001),
    ("nb-NO", 0x0f00860128062000),
    ("nl-NL", 0x0f7c8e0160a43a01),
    ("nn-NO", 0x0f00860128062000),
    ("pa-PK", 0x0f00000000000000),
    ("pl-PL", 0x0f00060160a60000),
    ("pt-BR", 0x0f30868160202200),
    ("pt-PT", 0x0f3c0e8160a02200),
    ("ro-RO", 0x0f448e0020a22200),
    ("ru-RU", 0x0f00000000000000),
    ("sk-SK", 0x0500860160800000),
    ("sl-SI", 0x0f00800100060000),
    ("sr-RS", 0x0f00060000a00000),
    ("sv-SE", 0x0f04060160842000),
    ("th-TH", 0x0f00000000a00000),
    ("tr-TR", 0x0000000000800000),
    ("uk-UA", 0x0f00060000000000),
    ("vi-VN", 0x0f000601400d8000),
    ("zh-CN", 0x0f00000020000000),
    ("zh-TW", 0x0f00000020000000),
];

const LABELS: Column = weavon_ast::word_column!(TERMS, 0);
const NAMES: Column = weavon_ast::word_column!(TERMS, 1);
const TAGS: Column = weavon_ast::word_column!(MASKS, 0);
const FORMS: [TermForm; TERMS.len()] = {
    let mut forms = [TermForm::Long; TERMS.len()];
    let mut i = 0;
    while i < TERMS.len() {
        forms[i] = TERMS[i].2;
        i += 1;
    }
    forms
};
const BITS: [u64; MASKS.len()] = {
    let mut bits = [0; MASKS.len()];
    let mut i = 0;
    while i < MASKS.len() {
        bits[i] = MASKS[i].1;
        i += 1;
    }
    bits
};

pub(super) fn extend(locale: &mut Locale, tag: &str) {
    let Some(index) = TAGS.find(tag) else {
        return;
    };
    let mut mask = BITS[index];
    while mask != 0 {
        let bit = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let (text, name, form) = (LABELS.get(bit), NAMES.get(bit), FORMS[bit]);
        let entry = (
            Term {
                name: name.to_owned(),
                form,
                number: None,
                gender: None,
                gender_form: None,
                matching: None,
            },
            text.to_owned(),
        );
        match locale.terms.binary_search_by(|(k, _)| k.as_str().cmp(name)) {
            Ok(idx) => {
                if !locale.terms[idx]
                    .1
                    .iter()
                    .any(|(_, existing)| existing.eq_ignore_ascii_case(text))
                {
                    locale.terms[idx].1.push(entry);
                }
            }
            Err(idx) => locale.terms.insert_at(idx, (name.to_owned(), one(entry))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_are_sorted_valid_and_match_embedded_locale_tags() {
        for (i, &term) in TERMS.iter().enumerate() {
            assert_eq!((LABELS.get(i), NAMES.get(i), FORMS[i]), term);
        }
        for (i, &(tag, mask)) in MASKS.iter().enumerate() {
            assert_eq!(TAGS.find(tag), Some(i));
            assert_eq!(BITS[i], mask);
        }
        for pair in MASKS.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{} >= {}", pair[0].0, pair[1].0);
        }
        let valid_bits = (1_u64 << TERMS.len()) - 1;
        for &(tag, mask) in &MASKS {
            assert_eq!(mask & !valid_bits, 0, "{tag}: out-of-range bits");
        }
        let mask_tags: Vec<&str> = MASKS.iter().map(|&(tag, _)| tag).collect();
        assert_eq!(mask_tags, weavon_data::csl::locale_tags());
    }
}
