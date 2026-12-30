use std::collections::BTreeMap;

use weavon_ast::Text;

use super::Context;

/// Extracts a BCP 47 language tag from a metadata value, matching Pandoc.
pub fn metadata_language(value: &weavon_ast::MetaValue) -> Option<Text> {
    match value {
        weavon_ast::MetaValue::MetaString(_)
        | weavon_ast::MetaValue::MetaInlines(_)
        | weavon_ast::MetaValue::MetaBlocks(_) => Some(crate::shared::stringify_meta(value)),
        weavon_ast::MetaValue::MetaBool(true) => Some(crate::shared::text_from("true")),
        weavon_ast::MetaValue::MetaBool(false) => Some(crate::shared::text_from("false")),
        _ => None,
    }
}

/// Sets the embedded translation table on `context` for `lang` lazily,
/// resolving BCP 47 fallbacks against `weavon-data`.
///
/// An absent, empty, or `"en"` tag uses the built-in English table without
/// allocating. In native mode, Chinese tags without an explicit script fall
/// back to `zh-Hans` or `zh-Hant`. An unknown tag reports
/// [`crate::LogMessage::CouldNotLoadTranslations`] on the first term lookup.
pub fn set_language(context: &mut Context, lang: Option<&str>) {
    let Some(text) = lang.filter(|lang| !lang.is_empty()) else {
        context.set_translations(None);
        return;
    };
    if text == "en" {
        context.set_translations(None);
        return;
    }
    let text = crate::shared::text_from(text);
    context.set_lazy_translations(Box::new(move |context| {
        let native = context.compat_mode().is_native();
        let Some(lookup) = weavon_data::terms::lang_candidates(&text, native) else {
            context.set_translations(Some(BTreeMap::new()));
            return;
        };
        match lookup
            .candidates
            .iter()
            .find_map(|tag| weavon_data::terms::term_table(tag))
        {
            Some(pairs) => {
                let mut map = BTreeMap::new();
                for &(key, value) in pairs {
                    map.insert(
                        crate::shared::text_from(key),
                        crate::shared::text_from(value),
                    );
                }
                context.set_translations(Some(map));
            }
            None => context.set_translation_missing(
                crate::shared::text_owned(lookup.full),
                crate::shared::text_owned(weavon_data::concat3(
                    "translations/",
                    &lookup.base,
                    ".yaml",
                )),
            ),
        }
    }));
}

/// Sets the embedded translation table on `context` from the `lang` entry of `meta`.
pub fn set_language_from_meta(context: &mut Context, meta: &weavon_ast::Meta) {
    let lang = meta.get("lang").and_then(metadata_language);
    set_language(context, lang.as_deref());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CompatMode, LogMessage, Term};

    #[test]
    fn set_language_resolves_embedded_tables_lazily_and_handles_modes() {
        let mut context = Context::pure();
        set_language(&mut context, Some("fr-CA"));
        assert!(context.has_pending_translations());
        assert_eq!(context.term(Term::Abstract), "Résumé");
        assert!(!context.has_pending_translations());

        set_language(&mut context, Some("de"));
        assert_eq!(context.term(Term::Abstract), "Zusammenfassung");

        set_language(&mut context, None);
        assert!(!context.has_pending_translations());
        assert_eq!(context.term(Term::Abstract), "Abstract");

        let mut native = Context::pure().with_compat(CompatMode::Native);
        set_language(&mut native, Some("zh-TW"));
        assert_eq!(native.term(Term::Figure), "圖");
        assert!(native.log().is_empty());

        let mut compat = Context::pure().with_compat(CompatMode::Pandoc);
        set_language(&mut compat, Some("zh-TW"));
        assert_eq!(compat.term(Term::Figure), "");
        assert_eq!(
            compat.log(),
            [
                LogMessage::CouldNotLoadTranslations("zh-TW".into(), "translations/zh.yaml".into()),
                LogMessage::NoTranslation("Figure".into()),
            ]
        );

        let mut invalid = Context::pure();
        set_language(&mut invalid, Some("@@"));
        assert_eq!(invalid.term(Term::Abstract), "");
        assert_eq!(
            invalid.log(),
            [LogMessage::NoTranslation("Abstract".into())]
        );
    }
}
