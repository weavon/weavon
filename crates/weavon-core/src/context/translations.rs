use std::collections::BTreeMap;

use weavon_ast::Text;

use crate::logging::LogMessage;

use super::{Context, Term, TranslationLoader};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum TranslationOrigin {
    #[default]
    Metadata,
    Explicit,
}

impl Context {
    /// Returns the translated label. Uses English when no table is set.
    /// Reports a warning each time a configured table has no entry for the label.
    /// Returns empty text for a missing entry.
    pub fn term(&mut self, term: Term) -> Text {
        self.load_pending_translations();
        self.report_missing_translation();
        let key = term.key();
        let Some(translations) = &self.state.translations else {
            return crate::shared::text_from(
                weavon_data::terms::term_table("en")
                    .and_then(|table| table.iter().find(|(name, _)| *name == key))
                    .map_or(key, |(_, value)| value),
            );
        };
        if let Some(value) = translations.get(key) {
            return value.clone();
        }
        self.report(LogMessage::NoTranslation(crate::shared::text_from(key)));
        Text::default()
    }

    /// Sets the table for a new translation phase. Uses English if the table is absent.
    ///
    /// The call replaces a loader of [`Context::set_lazy_translations`].
    pub fn set_translations(&mut self, translations: Option<BTreeMap<Text, Text>>) {
        self.inner.pending_translations = None;
        self.inner.translation_origin = if translations.is_some() {
            TranslationOrigin::Explicit
        } else {
            TranslationOrigin::Metadata
        };
        self.state.translations = translations;
        self.inner.missing_translation = None;
    }

    /// Starts a new translation phase whose table `loader` sets on the first
    /// term lookup. A conversion that looks up no term does not load the table.
    ///
    /// Until the load, the phase uses English, as after `set_translations(None)`.
    /// [`Context::set_translations`] and [`Context::set_translation_missing`]
    /// replace the loader.
    ///
    /// ```
    /// use weavon_core::{Context, Term};
    ///
    /// let mut context = Context::pure();
    /// context.set_lazy_translations(Box::new(|context: &mut Context| {
    ///     context.set_translations(Some([("Figure".into(), "Abbildung".into())].into()));
    /// }));
    /// assert!(context.state.translations.is_none());
    /// assert_eq!(context.term(Term::Figure), "Abbildung");
    /// ```
    pub fn set_lazy_translations(&mut self, loader: TranslationLoader) {
        self.set_translations(None);
        self.inner.pending_translations = Some(loader);
    }

    /// Runs the loader of [`Context::set_lazy_translations`] now, if it did not
    /// run yet. Call it before a direct read of `state.translations`.
    pub fn load_pending_translations(&mut self) {
        if let Some(loader) = self.inner.pending_translations.take() {
            let origin = self.inner.translation_origin;
            loader(self);
            self.inner.translation_origin = origin;
        }
    }

    pub(crate) fn has_explicit_translations(&self) -> bool {
        self.inner.translation_origin == TranslationOrigin::Explicit
            && self.state.translations.is_some()
    }

    /// Returns the translation table of the current phase, after the loader
    /// of [`Context::set_lazy_translations`] ran. `None` means English. Use
    /// it in place of a direct read of `state.translations`, which is still
    /// `None` while the loader waits.
    ///
    /// ```
    /// use weavon_core::Context;
    ///
    /// let mut context = Context::pure();
    /// context.set_lazy_translations(Box::new(|context: &mut Context| {
    ///     context.set_translations(Some([("Figure".into(), "Abbildung".into())].into()));
    /// }));
    /// let table = context.translations_loaded();
    /// assert_eq!(table.and_then(|t| t.get("Figure")).map(|v| v.as_str()), Some("Abbildung"));
    /// ```
    pub fn translations_loaded(&mut self) -> Option<&BTreeMap<Text, Text>> {
        self.load_pending_translations();
        self.state.translations.as_ref()
    }

    /// Returns `true` while a loader of [`Context::set_lazy_translations`] waits
    /// for the first term lookup.
    pub fn has_pending_translations(&self) -> bool {
        self.inner.pending_translations.is_some()
    }

    /// Records a missing table for a new translation phase.
    /// The first term lookup reports the locale and path.
    ///
    /// The call replaces a loader of [`Context::set_lazy_translations`].
    pub fn set_translation_missing(&mut self, locale: Text, path: Text) {
        self.inner.pending_translations = None;
        self.inner.translation_origin = TranslationOrigin::Metadata;
        self.state.translations = Some(BTreeMap::new());
        self.inner.missing_translation = Some((locale, path));
        for hold in &mut self.inner.held {
            hold.reported_missing_translation = false;
        }
    }

    fn report_missing_translation(&mut self) {
        let missing = if let Some(hold) = self.inner.held.last_mut() {
            if hold.reported_missing_translation {
                return;
            }
            hold.reported_missing_translation = true;
            self.inner.missing_translation.clone()
        } else {
            self.inner.missing_translation.take()
        };
        if let Some((locale, path)) = missing {
            self.report(LogMessage::CouldNotLoadTranslations(locale, path));
        }
    }
}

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
#[inline(never)]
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
        load_embedded_language(context, &text);
    }));
}

#[inline(never)]
fn load_embedded_language(context: &mut Context, text: &str) {
    let native = context.compat_mode().is_native();
    let Some(lookup) = weavon_data::terms::lang_candidates(text, native) else {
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
            crate::shared::text_owned(weavon_data::concat3("translations/", &lookup.base, ".yaml")),
        ),
    }
}

/// Returns `true` when the active translation table was installed directly
/// via [`Context::set_translations`] rather than from a language tag or
/// lazy loader.
pub fn has_explicit_translations(context: &Context) -> bool {
    context.has_explicit_translations()
}

/// Sets the embedded translation table on `context` from the `lang` entry of `meta`.
///
/// When `meta` has no `lang` entry, preserves a translation table installed
/// directly via [`Context::set_translations`] and resets any metadata-loaded
/// table back to English.
#[inline(never)]
pub fn set_language_from_meta(context: &mut Context, meta: &weavon_ast::Meta) {
    match meta.get("lang").and_then(metadata_language) {
        Some(lang) => set_language(context, Some(&lang)),
        None if context.has_explicit_translations() => {}
        None => set_language(context, None),
    }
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

    #[test]
    fn set_language_from_meta_preserves_explicit_table_and_resets_metadata_table() {
        let mut context = Context::pure();
        let empty = weavon_ast::Meta::default();

        context.set_translations(Some([("Abstract".into(), "Zusammenfassung".into())].into()));
        assert!(context.has_explicit_translations());
        set_language_from_meta(&mut context, &empty);
        assert_eq!(context.term(Term::Abstract), "Zusammenfassung");

        let mut en_meta = weavon_ast::Meta::default();
        en_meta.insert("lang", weavon_ast::MetaValue::MetaString("en".into()));
        set_language_from_meta(&mut context, &en_meta);
        assert!(!context.has_explicit_translations());
        assert_eq!(context.term(Term::Abstract), "Abstract");

        context.set_translations(Some([("Abstract".into(), "Zusammenfassung".into())].into()));
        let mut blank_meta = weavon_ast::Meta::default();
        blank_meta.insert("lang", weavon_ast::MetaValue::MetaString("".into()));
        set_language_from_meta(&mut context, &blank_meta);
        assert_eq!(context.term(Term::Abstract), "Abstract");

        let mut fr_meta = weavon_ast::Meta::default();
        fr_meta.insert("lang", weavon_ast::MetaValue::MetaString("fr-CA".into()));
        set_language_from_meta(&mut context, &fr_meta);
        assert_eq!(context.term(Term::Abstract), "Résumé");
        assert!(!context.has_explicit_translations());
        set_language_from_meta(&mut context, &empty);
        assert_eq!(context.term(Term::Abstract), "Abstract");
    }
}
