use super::*;
use weavon_core::shared::IntoText;

/// The tag of a language that a document names, such as in
/// `\foreignlanguage{french}`. Native mode knows more names than Pandoc, and
/// gives `norsk` the tag of Bokmål.
pub(in super::super) fn babel_language(name: &str, native: bool) -> Option<&'static str> {
    if native && name == "norsk" {
        return Some("nb");
    }
    let tag = pandoc_language(name);
    if tag.is_some() || !native {
        return tag;
    }
    weavon_ast::match_name! { name,
        "belarusian" => Some("be"),
        "georgian" => Some("ka"),
        "macedonian" => Some("mk"),
        "malay" => Some("ms"),
        "persian" => Some("fa"),
        _ => weavon_data::terms::babel_language_tag(name),
    }
}

fn pandoc_language(name: &str) -> Option<&'static str> {
    command_text! { name,
        "afrikaans" => "af",
        "albanian" => "sq",
        "american" => "en-US",
        "amharic" => "am",
        "arabic" => "ar",
        "armenian" => "hy",
        "assamese" => "as",
        "asturian" => "ast",
        "australian" => "en-AU",
        "austrian" => "de-AT-1901",
        "basque" => "eu",
        "bengali" => "bn",
        "breton" => "br",
        "british" => "en-GB",
        "bulgarian" => "bg",
        "canadian" => "en-CA",
        "catalan" => "ca",
        "classiclatin" => "la-x-classic",
        "coptic" => "cop",
        "croatian" => "hr",
        "czech" => "cs",
        "danish" => "da",
        "divehi" => "dv",
        "dutch" => "nl",
        "english" => "en",
        "esperanto" => "eo",
        "estonian" => "et",
        "ethiopic" => "gez",
        "farsi" => "fa",
        "finnish" => "fi",
        "french" => "fr",
        "friulan" => "fur",
        "galician" => "gl",
        "german" => "de-DE-1901",
        "greek" => "el",
        "gujarati" => "gu",
        "hebrew" => "he",
        "hindi" => "hi",
        "icelandic" => "is",
        "indonesian" => "id",
        "interlingua" => "ia",
        "irish" => "ga",
        "italian" => "it",
        "japanese" => "ja",
        "kannada" => "kn",
        "khmer" => "km",
        "korean" => "ko",
        "kurmanji" => "kmr",
        "lao" => "lo",
        "latin" => "la",
        "latvian" => "lv",
        "lithuanian" => "lt",
        "lowersorbian" | "lsorbian" => "dsb",
        "magyar" => "hu",
        "malayalam" => "ml",
        "marathi" => "mr",
        "mongolian" => "mn",
        "naustrian" => "de-AT",
        "newzealand" => "en-NZ",
        "ngerman" => "de-DE",
        "nko" => "nqo",
        "norsk" => "no",
        "nswissgerman" => "de-CH",
        "nynorsk" => "nn",
        "occitan" => "oc",
        "oriya" => "or",
        "piedmontese" => "pms",
        "pinyin" => "zh-Latn-pinyin",
        "polish" => "pl",
        "polutonikogreek" | "polytonicgreek" => "el-polyton",
        "portuguese" => "pt",
        "punjabi" => "pa",
        "romanian" => "ro",
        "romansh" => "rm",
        "russian" => "ru",
        "samin" => "se",
        "sanskrit" => "sa",
        "scottish" => "gd",
        "serbian" => "sr",
        "serbianc" => "sr-Cyrl",
        "slovak" => "sk",
        "slovene" | "slovenian" => "sl",
        "spanish" => "es",
        "swedish" => "sv",
        "swissgerman" => "de-CH-1901",
        "syriac" => "syr",
        "tamil" => "ta",
        "telugu" => "te",
        "thai" => "th",
        "tibetan" => "bo",
        "turkish" => "tr",
        "turkmen" => "tk",
        "ukrainian" => "uk",
        "uppersorbian" | "usorbian" => "hsb",
        "urdu" => "ur",
        "vietnamese" => "vi",
        "welsh" => "cy",
    }
}

/// The tag of a command such as `\textfrench`.
#[inline]
pub(super) fn language_command(name: &str, native: bool) -> Option<&'static str> {
    let language = name.strip_prefix("text")?;
    if language.is_empty() || !language.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    match language {
        "german" => Some("de"),
        _ if !native && has_no_command(language) => None,
        _ => babel_language(language, native),
    }
}

/// True for a language that Pandoc knows only by its name. It does not know a
/// command such as `\textbritish`.
fn has_no_command(language: &str) -> bool {
    weavon_ast::is_name!(
        language,
        "american"
            | "australian"
            | "austrian"
            | "british"
            | "canadian"
            | "classiclatin"
            | "lowersorbian"
            | "naustrian"
            | "newzealand"
            | "ngerman"
            | "nswissgerman"
            | "polutonikogreek"
            | "polytonicgreek"
            | "slovene"
            | "swissgerman"
            | "uppersorbian"
    )
}

pub(in super::super) fn language_attr(language: &str) -> Attr {
    Attr::new("", vec![], vec![("lang".into_text(), language.into_text())])
}

pub(in super::super) fn dir_attr(dir: &str) -> Attr {
    Attr::new("", vec![], vec![("dir".into_text(), dir.into_text())])
}

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(in super::super) fn caption_language(&mut self) -> R<()> {
        self.skip_options()?;
        let language = self.argument_text()?;
        let p = &mut *self.0;
        translations::switch(p.context, &mut p.translation_tables, &language);
        Ok(())
    }
}
