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
    weavon_ast::match_name! { name,
        "afrikaans" => Some("af"),
        "albanian" => Some("sq"),
        "american" => Some("en-US"),
        "amharic" => Some("am"),
        "arabic" => Some("ar"),
        "armenian" => Some("hy"),
        "assamese" => Some("as"),
        "asturian" => Some("ast"),
        "australian" => Some("en-AU"),
        "austrian" => Some("de-AT-1901"),
        "basque" => Some("eu"),
        "bengali" => Some("bn"),
        "breton" => Some("br"),
        "british" => Some("en-GB"),
        "bulgarian" => Some("bg"),
        "canadian" => Some("en-CA"),
        "catalan" => Some("ca"),
        "classiclatin" => Some("la-x-classic"),
        "coptic" => Some("cop"),
        "croatian" => Some("hr"),
        "czech" => Some("cs"),
        "danish" => Some("da"),
        "divehi" => Some("dv"),
        "dutch" => Some("nl"),
        "english" => Some("en"),
        "esperanto" => Some("eo"),
        "estonian" => Some("et"),
        "ethiopic" => Some("gez"),
        "farsi" => Some("fa"),
        "finnish" => Some("fi"),
        "french" => Some("fr"),
        "friulan" => Some("fur"),
        "galician" => Some("gl"),
        "german" => Some("de-DE-1901"),
        "greek" => Some("el"),
        "gujarati" => Some("gu"),
        "hebrew" => Some("he"),
        "hindi" => Some("hi"),
        "icelandic" => Some("is"),
        "indonesian" => Some("id"),
        "interlingua" => Some("ia"),
        "irish" => Some("ga"),
        "italian" => Some("it"),
        "japanese" => Some("ja"),
        "kannada" => Some("kn"),
        "khmer" => Some("km"),
        "korean" => Some("ko"),
        "kurmanji" => Some("kmr"),
        "lao" => Some("lo"),
        "latin" => Some("la"),
        "latvian" => Some("lv"),
        "lithuanian" => Some("lt"),
        "lowersorbian" | "lsorbian" => Some("dsb"),
        "magyar" => Some("hu"),
        "malayalam" => Some("ml"),
        "marathi" => Some("mr"),
        "mongolian" => Some("mn"),
        "naustrian" => Some("de-AT"),
        "newzealand" => Some("en-NZ"),
        "ngerman" => Some("de-DE"),
        "nko" => Some("nqo"),
        "norsk" => Some("no"),
        "nswissgerman" => Some("de-CH"),
        "nynorsk" => Some("nn"),
        "occitan" => Some("oc"),
        "oriya" => Some("or"),
        "piedmontese" => Some("pms"),
        "pinyin" => Some("zh-Latn-pinyin"),
        "polish" => Some("pl"),
        "polutonikogreek" | "polytonicgreek" => Some("el-polyton"),
        "portuguese" => Some("pt"),
        "punjabi" => Some("pa"),
        "romanian" => Some("ro"),
        "romansh" => Some("rm"),
        "russian" => Some("ru"),
        "samin" => Some("se"),
        "sanskrit" => Some("sa"),
        "scottish" => Some("gd"),
        "serbian" => Some("sr"),
        "serbianc" => Some("sr-Cyrl"),
        "slovak" => Some("sk"),
        "slovene" | "slovenian" => Some("sl"),
        "spanish" => Some("es"),
        "swedish" => Some("sv"),
        "swissgerman" => Some("de-CH-1901"),
        "syriac" => Some("syr"),
        "tamil" => Some("ta"),
        "telugu" => Some("te"),
        "thai" => Some("th"),
        "tibetan" => Some("bo"),
        "turkish" => Some("tr"),
        "turkmen" => Some("tk"),
        "ukrainian" => Some("uk"),
        "uppersorbian" | "usorbian" => Some("hsb"),
        "urdu" => Some("ur"),
        "vietnamese" => Some("vi"),
        "welsh" => Some("cy"),
        _ => None,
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
