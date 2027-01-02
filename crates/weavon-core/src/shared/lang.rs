//! A parser for BCP 47 language tags, such as `sr-Latn-RS`.

/// A BCP 47 language tag, split into its subtags.
///
/// [`Bcp47Lang::parse`] accepts `-` and `_` as separators and ignores letter
/// case. [`Bcp47Lang::canonical`] gives the standard case: a lowercase
/// language, a title-case script and an uppercase region.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bcp47Lang {
    /// The primary language subtag, for example `en` or `zh`.
    pub language: String,
    /// The script subtag, for example `Latn`.
    pub script: Option<String>,
    /// The region subtag, for example `US` or `419`.
    pub region: Option<String>,
    /// The variant subtags, for example `1901` or `valencia`.
    pub variants: Vec<String>,
    /// The extension and private use subtags, each sequence with its
    /// singleton, for example `u-ca-gregory` or `x-mine`.
    pub extensions: Vec<String>,
}

fn is_alpha(subtag: &str) -> bool {
    subtag.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn is_digits(subtag: &str) -> bool {
    subtag.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_alphanumeric(subtag: &str) -> bool {
    subtag.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn title_case(subtag: &str) -> String {
    let lower = subtag.to_ascii_lowercase();
    let mut chars = lower.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_ascii_uppercase().to_string() + chars.as_str()
    })
}

impl Bcp47Lang {
    /// Parses a tag. Returns `None` for a tag that does not have the form
    /// `language[-script][-region][-variant...][-extension...]`.
    ///
    /// The language has 2 to 8 letters, the script 4 letters, the region 2
    /// letters or 3 digits, and a variant 5 to 8 characters or a digit and 3
    /// characters. An extension is a singleton letter or digit with subtags
    /// of 2 to 8 characters. `x` starts private use subtags of 1 to 8
    /// characters, which last to the end of the tag.
    pub fn parse(tag: &str) -> Option<Self> {
        let mut subtags = tag.split(['-', '_']).peekable();
        let language = subtags.next()?;
        if !(2..=8).contains(&language.len()) || !is_alpha(language) {
            return None;
        }
        let mut lang = Bcp47Lang {
            language: language.to_ascii_lowercase(),
            script: None,
            region: None,
            variants: Vec::new(),
            extensions: Vec::new(),
        };
        if let Some(script) = subtags.next_if(|s| s.len() == 4 && is_alpha(s)) {
            lang.script = Some(title_case(script));
        }
        if let Some(region) =
            subtags.next_if(|s| (s.len() == 2 && is_alpha(s)) || (s.len() == 3 && is_digits(s)))
        {
            lang.region = Some(region.to_ascii_uppercase());
        }
        while let Some(variant) = subtags.next_if(|s| {
            is_alphanumeric(s)
                && ((5..=8).contains(&s.len())
                    || (s.len() == 4 && s.as_bytes()[0].is_ascii_digit()))
        }) {
            lang.variants.push(variant.to_ascii_lowercase());
        }
        while let Some(singleton) = subtags.next() {
            if singleton.len() != 1 || !is_alphanumeric(singleton) {
                return None;
            }
            let singleton = singleton.to_ascii_lowercase();
            let private = singleton == "x";
            let min = if private { 1 } else { 2 };
            let mut sequence = singleton;
            let mut count = 0;
            while let Some(subtag) = subtags.next_if(|s| {
                (private || s.len() != 1) && (min..=8).contains(&s.len()) && is_alphanumeric(s)
            }) {
                sequence.push('-');
                sequence.push_str(&subtag.to_ascii_lowercase());
                count += 1;
            }
            if count == 0 {
                return None;
            }
            lang.extensions.push(sequence);
            if private && subtags.peek().is_some() {
                return None;
            }
        }
        Some(lang)
    }

    /// Returns the tag with `-` separators and the standard letter case.
    pub fn canonical(&self) -> String {
        let mut parts: Vec<&str> = vec![&self.language];
        parts.extend(self.script.as_deref());
        parts.extend(self.region.as_deref());
        parts.extend(self.variants.iter().map(String::as_str));
        parts.extend(self.extensions.iter().map(String::as_str));
        parts.join("-")
    }

    /// Returns the tags to try for a lookup, most specific first, as ADR 24
    /// describes: the full tag, then the language and the script when the
    /// tag has more subtags, then the language alone. The list has no
    /// duplicates.
    ///
    /// For example, `sr-Latn-RS` gives `sr-Latn-RS`, `sr-Latn` and `sr`.
    pub fn fallback_tags(&self) -> Vec<String> {
        let mut tags = vec![self.canonical()];
        if let Some(script) = &self.script {
            tags.push(weavon_data::concat3(&self.language, "-", script));
        }
        tags.push(self.language.clone());
        tags.dedup();
        tags
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_subtag_kind() {
        let lang = Bcp47Lang::parse("SR_latn-rs-1901-u-CA-gregory-x-Mine").unwrap();
        assert_eq!(lang.language, "sr");
        assert_eq!(lang.script.as_deref(), Some("Latn"));
        assert_eq!(lang.region.as_deref(), Some("RS"));
        assert_eq!(lang.variants, ["1901"]);
        assert_eq!(lang.extensions, ["u-ca-gregory", "x-mine"]);
        assert_eq!(lang.canonical(), "sr-Latn-RS-1901-u-ca-gregory-x-mine");
    }

    #[test]
    fn parses_common_tags() {
        for (tag, canonical) in [
            ("en", "en"),
            ("en-us", "en-US"),
            ("de-CH-1996", "de-CH-1996"),
            ("es-419", "es-419"),
            ("zh-hant", "zh-Hant"),
            ("ca-valencia", "ca-valencia"),
            ("haw", "haw"),
            ("en-x-a", "en-x-a"),
        ] {
            assert_eq!(
                Bcp47Lang::parse(tag).map(|lang| lang.canonical()),
                Some(canonical.to_owned()),
                "{tag}"
            );
        }
    }

    #[test]
    fn rejects_malformed_tags() {
        for tag in [
            "",
            "e",
            "toolonglanguage",
            "en-",
            "en--US",
            "en-US-x",
            "en-u",
            "en-u-x-a",
            "1en",
            "en-US-ab",
            "en-x-abcdefghi",
            "de-Lat",
        ] {
            assert_eq!(Bcp47Lang::parse(tag), None, "{tag}");
        }
    }

    #[test]
    fn falls_back_from_the_full_tag_to_the_language() {
        let tags = |tag: &str| Bcp47Lang::parse(tag).unwrap().fallback_tags();
        assert_eq!(tags("sr-Latn-RS"), ["sr-Latn-RS", "sr-Latn", "sr"]);
        assert_eq!(tags("en-US"), ["en-US", "en"]);
        assert_eq!(tags("zh-Hant"), ["zh-Hant", "zh"]);
        assert_eq!(tags("en"), ["en"]);
        assert_eq!(tags("de-CH-1996"), ["de-CH-1996", "de"]);
    }
}
