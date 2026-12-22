//! Babel language names for BCP 47 language tags.
//!
//! The table comes from black-box tests of the oracle, which wrote a span with
//! a `lang` attribute for each tag.

/// Returns the Babel name for a BCP 47 language tag, or `None` when Babel has
/// no name for the language.
pub(crate) fn babel_name(tag: &str) -> Option<&'static str> {
    let lang = weavon_citeproc::parse_lang(tag).ok()?;
    let region = lang.region.as_deref().unwrap_or_default();
    let script = lang.script.as_deref().unwrap_or_default();
    let variant = |name: &str| lang.variants.iter().any(|v| v == name);
    let name = match (lang.language.as_str(), region) {
        ("de", "AT") if variant("1901") => "austrian",
        ("de", "AT") => "naustrian",
        ("de", "CH") if variant("1901") => "swissgerman",
        ("de", "CH") => "nswissgerman",
        ("de", _) if variant("1901") => "german",
        ("de", _) => "ngerman",
        ("en", "AU") => "australian",
        ("en", "CA") => "canadian",
        ("en", "GB" | "UK") => "british",
        ("en", "NZ") => "newzealand",
        ("en", "US") => "american",
        ("pt", "BR") => "brazilian",
        ("el", _) if variant("polyton") => "polytonicgreek",
        ("sr", _) if script == "Cyrl" => "serbianc",
        ("zh", "HK") if script == "Hans" => "chinese-hans-hk",
        ("zh", "MO") if script == "Hans" => "chinese-hans-mo",
        ("zh", _) if script == "Hans" => "chinese-hans",
        ("zh", "HK") if script == "Hant" => "chinese-hant-hk",
        ("zh", "MO") if script == "Hant" => "chinese-hant-mo",
        ("zh", _) if script == "Hant" => "chinese-hant",
        (language, _) => return base_name(language),
    };
    Some(name)
}

fn base_name(language: &str) -> Option<&'static str> {
    let name = weavon_ast::match_name! { language,
        "af" => "afrikaans",
        "am" => "amharic",
        "ar" => "arabic",
        "as" => "assamese",
        "ast" => "asturian",
        "bg" => "bulgarian",
        "bn" => "bengali",
        "bo" => "tibetan",
        "br" => "breton",
        "ca" => "catalan",
        "cop" => "coptic",
        "cs" => "czech",
        "cy" => "welsh",
        "da" => "danish",
        "dsb" => "lowersorbian",
        "dv" => "divehi",
        "el" => "greek",
        "en" => "english",
        "eo" => "esperanto",
        "es" => "spanish",
        "et" => "estonian",
        "eu" => "basque",
        "fa" => "persian",
        "fi" => "finnish",
        "fr" => "french",
        "fur" => "friulan",
        "ga" => "irish",
        "gd" => "scottish",
        "gl" => "galician",
        "grc" => "ancientgreek",
        "gu" => "gujarati",
        "he" => "hebrew",
        "hi" => "hindi",
        "hr" => "croatian",
        "hsb" => "uppersorbian",
        "hu" => "magyar",
        "hy" => "armenian",
        "ia" => "interlingua",
        "id" => "indonesian",
        "ie" => "interlingua",
        "is" => "icelandic",
        "it" => "italian",
        "ja" => "japanese",
        "km" => "khmer",
        "kmr" => "kurmanji",
        "kn" => "kannada",
        "ko" => "korean",
        "la" => "latin",
        "lo" => "lao",
        "lt" => "lithuanian",
        "lv" => "latvian",
        "ml" => "malayalam",
        "mn" => "mongolian",
        "mr" => "marathi",
        "nb" | "no" => "norsk",
        "nl" => "dutch",
        "nn" => "nynorsk",
        "nqo" => "nko",
        "oc" => "occitan",
        "or" => "oriya",
        "pa" => "punjabi",
        "pl" => "polish",
        "pms" => "piedmontese",
        "pt" => "portuguese",
        "rm" => "romansh",
        "ro" => "romanian",
        "ru" => "russian",
        "sa" => "sanskrit",
        "se" => "samin",
        "sk" => "slovak",
        "sl" => "slovene",
        "sq" => "albanian",
        "sr" => "serbian",
        "sv" => "swedish",
        "syr" => "syriac",
        "ta" => "tamil",
        "te" => "telugu",
        "th" => "thai",
        "ti" | "gez" => "ethiopic",
        "tk" => "turkmen",
        "tr" => "turkish",
        "uk" => "ukrainian",
        "ur" => "urdu",
        "vi" => "vietnamese",
        "zh" => "chinese",
        _ => return None,
    };
    Some(name)
}

/// Reports whether <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> loads this Babel language via `provide=*`
/// (setting `babeloptions` to `provide=*` when it is the main document
/// language and omitting it from `babel-otherlangs`).
pub(crate) fn babel_needs_provide(babel_name: &str) -> bool {
    weavon_ast::is_name!(
        babel_name,
        "amharic"
            | "ancientgreek"
            | "arabic"
            | "armenian"
            | "assamese"
            | "asturian"
            | "bengali"
            | "chinese"
            | "chinese-hans"
            | "chinese-hans-hk"
            | "chinese-hans-mo"
            | "chinese-hant"
            | "chinese-hant-hk"
            | "chinese-hant-mo"
            | "coptic"
            | "divehi"
            | "ethiopic"
            | "gujarati"
            | "hebrew"
            | "indonesian"
            | "japanese"
            | "kannada"
            | "khmer"
            | "korean"
            | "kurmanji"
            | "lao"
            | "lowersorbian"
            | "malayalam"
            | "marathi"
            | "mongolian"
            | "nko"
            | "oriya"
            | "persian"
            | "polytonicgreek"
            | "punjabi"
            | "russian"
            | "sanskrit"
            | "syriac"
            | "tamil"
            | "telugu"
            | "thai"
            | "tibetan"
            | "turkmen"
            | "ukrainian"
            | "uppersorbian"
            | "urdu"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_scripts_and_variants_select_names() {
        assert_eq!(babel_name("de"), Some("ngerman"));
        assert_eq!(babel_name("de-AT-1901"), Some("austrian"));
        assert_eq!(babel_name("de-1901"), Some("german"));
        assert_eq!(babel_name("en-UK"), Some("british"));
        assert_eq!(babel_name("en-IN"), Some("english"));
        assert_eq!(babel_name("en-x"), Some("english"));
        assert_eq!(babel_name("sr-Cyrl"), Some("serbianc"));
        assert_eq!(babel_name("zh-Hant"), Some("chinese-hant"));
        assert_eq!(babel_name("el-polyton"), Some("polytonicgreek"));
        assert_eq!(babel_name("pt-BR"), Some("brazilian"));
        assert_eq!(babel_name("zh-Hans-HK"), Some("chinese-hans-hk"));
        assert_eq!(babel_name("zh-Hant-MO"), Some("chinese-hant-mo"));
        assert_eq!(babel_name("xx"), None);
        assert_eq!(babel_name("gsw-CH"), None);
        assert_eq!(babel_name(""), None);
    }

    /// The names of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for tags whose subtags are not in order.
    #[test]
    fn a_tag_ends_at_the_first_subtag_that_is_not_in_order() {
        for (tag, name) in [
            ("en_GB", Some("british")),
            ("en-GB x", Some("british")),
            ("en-US-GB", Some("american")),
            ("en-US-419", Some("american")),
            ("en-US-u-co-phonebk", Some("american")),
            ("en-419-US", Some("english")),
            ("en--US", Some("english")),
            ("en-a-US", Some("english")),
            ("en-abcde-US", Some("english")),
            ("en-Latn-Cyrl-GB", Some("english")),
            ("zh-Hant-latn", Some("chinese-hant")),
            ("zh-min-nan", None),
            ("en-abc", None),
        ] {
            assert_eq!(babel_name(tag), name, "{tag}");
        }
    }
}
